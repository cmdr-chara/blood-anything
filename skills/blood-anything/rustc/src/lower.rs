mod any_error;
mod glyph;
mod glyph_raster;
mod pixel_alpha;
mod ceded;
pub(crate) use any_error::DEBUG as ANY_ERROR_DEBUG;
mod atomic;
mod branch_choice;
mod branch_match;
mod box_dispatch;
mod boxed_callback;
pub(crate) use boxed_callback::BoxedCallback;
pub(crate) use box_dispatch::{BoxDispatch, BoxReceiver};
mod byte_cursor;
mod byte_order;
mod byte_search;
pub(crate) use atomic::atomic_store_wrapper;
mod calls;
mod component;
pub(crate) use component::{ComponentKind, ComponentOp};
mod clock;
mod color_profile;
mod qoi;
mod webp;
mod ravif;
mod image_cast;
mod image_open;
mod mask_rows;
mod packed_zip;
mod successors;
mod returned_scan;
pub(crate) use returned_scan::ReturnedScan;
mod random;
mod constants;
mod global_objects;
mod hook_dispatch;
mod callback_builder;
pub(crate) use callback_builder::CallbackBuilder;
mod field_dispatch;
mod format_adapter;
mod once_chain;
mod once_tail;
mod mapped_exact;
mod iterator_query;
mod slot_terminal;
mod bounded_heap;
mod host_field;
mod split_loan;
pub(crate) use split_loan::SplitLoan;
pub(crate) use host_field::{Buffer, HostField};
mod field_reader;
mod slice_reader;
pub(crate) use slice_reader::SliceReader;
pub(crate) use field_dispatch::FieldDispatch;
mod field_take;
pub(crate) use field_take::FieldTake;
mod rc_projection;
pub(crate) use rc_projection::RcProjection;
pub(crate) use hook_dispatch::HookDispatch;
pub(crate) use global_objects::static_handle_writer;
mod cursors;
mod cursor_loop;
mod cow_payload;
mod decimal;
mod derived_debug;
mod directional;
mod counted_loan;
mod dynamic_field;
pub(crate) use dynamic_field::DynamicField;
mod drop_glue;
mod tagged_pair;
pub(crate) use tagged_pair::TaggedPair;
mod dynamic_output;
mod static_object;
pub(crate) use dynamic_output::DynamicOutput;
mod integer;
mod indexed_read;
mod indexed_slice;
pub(crate) use indexed_read::IndexedRead;
mod iter;
mod exact_chunks;
mod jpeg_encoder;
mod png_encoder;
mod key_table;
mod set_visit;
mod generic_hash;
mod map_cursor;
mod map_read;
mod reader_lines;
mod bounded_copy;
mod locked_rows;
mod locked_os;
mod locked_table;
pub(crate) use locked_table::TableCapacity;
mod tree_cursor;
mod tree_hash;
mod map_projection;
mod map_visit;
pub(crate) use map_visit::MapVisit;
mod map_tree;
mod loan_operation;
pub(crate) use loan_operation::loan_pair_site;
pub(crate) mod narrowed;
mod nested_option;
mod optional_reader;
pub(crate) use optional_reader::OptionalReader;
mod staged_writer;
pub(crate) use staged_writer::StagedWriter;
mod staged_reader;
pub(crate) use staged_reader::StagedReader;
mod state_loan;
mod state_default;
pub(crate) use state_loan::state_loan;
mod state_methods;
pub(crate) use state_methods::{LoanOperation, StateMethod, emit_state_methods, propagate_state_methods};
mod mir_inline;
mod num_bigint;
mod ndarray;
mod num_cast;
mod owned_chain;
mod link_view;
pub(crate) use link_view::LinkView;
mod tree_lookup;
pub(crate) use tree_lookup::{PointerLookup, TreeLookup};
mod pointer_cursor;
mod pod;
mod pod_rows;
pub(crate) use pod_rows::PodRows;
pub(crate) use pointer_cursor::PointerCursor;
mod slice_order;
mod slice_origin;
mod slice_variant;
pub(crate) use slice_variant::slice_variant_param;
mod symbolic_rows;
mod partial;
mod range_reader;
pub(crate) use range_reader::{shared_read_call, shared_read_wrapper};
mod projected_slice;
mod projected_check;
mod projected_update;
mod rc_owner;
pub(crate) use rc_owner::RcOwner;
mod rc_dispatch;
pub(crate) use rc_dispatch::RcDispatch;
mod rc_slots;
pub(crate) use rc_slots::RcSlots;
mod cell_clone;
pub(crate) use cell_clone::CellClone;
mod cell_path;
mod shared_write;
pub(crate) use shared_write::SharedWrite;
mod shared_read;
pub(crate) use shared_read::SharedRead;
mod text;
mod thread_local;
pub(crate) use thread_local::{ThreadLoad, ThreadNotify, ThreadOnce, ThreadOwner};
mod traits;
pub(crate) use traits::{iterator_method_overridden, iterator_try_fold_overridden};
mod transparent;
pub(crate) use transparent::{mutable_regroup, returns_regrouped_slice, virtual_slice_conversion};
mod vector_tree;
mod wide;
mod wide_division;

// Callers check the result coercion independently (e.g. Rc unsizing).
fn new_argument<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
    item: rustc_span::Symbol,
) -> Option<&'tcx Expr<'tcx>> {
    constructor_input(tcx, check, expr, item, "new")
}

fn constructor_input<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
    item: rustc_span::Symbol,
    method: &str,
) -> Option<&'tcx Expr<'tcx>> {
    let E::Call(ctor, [value]) = expr.kind else {
        return None;
    };
    let E::Path(ref path) = ctor.kind else {
        return None;
    };
    let Res::Def(DefKind::AssocFn, id) = check.qpath_res(path, ctor.hir_id) else {
        return None;
    };
    let owner = tcx
        .type_of(tcx.impl_of_assoc(id)?)
        .skip_binder()
        .ty_adt_def()?;
    (tcx.is_diagnostic_item(item, owner.did())
        && tcx.trait_of_assoc(id).is_none()
        && tcx.item_name(id).as_str() == method)
    .then_some(value)
}

pub(crate) fn debug_sequence(buf: &str, value: &str, at: &str, item: &str) -> String {
    format!(
        "{{ let {at}: u64 = 0u64
{buf}.push(\"[\")
while {at} < {value}.len() {{
if {at} != 0u64 {{ {buf}.push(\", \") }}
{item}
{at} = {at} + 1u64
}}
{buf}.push(\"]\")
}}"
    )
}

// Cargo verifies the release tree. Check that the actual definition comes
// from that same source file, including the hash rustc saw at compile time.
pub(crate) fn verified_definition(
    tcx: TyCtxt<'_>, id: DefId, variable: &str, md5: &str, sha256: &str,
) -> bool {
    let Some(path) = std::env::var_os(variable) else {
        return false;
    };
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    file.name.clone().into_local_path().as_deref() == Some(std::path::Path::new(&path))
        && [md5, sha256].contains(&file.src_hash.to_string().as_str())
}

use crate::program::{
    Call, Effects, Key, Program, builtin_derived_impl, normalized_signature, track_caller,
};
use crate::types::{Code, dynamic, ident, result_parts, type_param_name, wide_int};
use byte_cursor::ByteCursor;
pub(crate) use constants::ConstantExpr;
use hir::intravisit;
use hir::{
    Expr, ExprKind as E, LoopSource, MatchSource, Pat, PatExprKind, PatKind, StmtKind, UnOp,
    def::DefKind, def::Res, def_id::DefId,
};
pub(crate) use num_cast::{num_cast_free_method, num_cast_impl};
use rustc_ast::{AsmMacro, InlineAsmOptions, InlineAsmTemplatePiece, LitIntType, LitKind};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_middle::ty::consts::ConstExt;
use rustc_middle::ty::util::IntTypeExt;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::sym;
use std::cell::RefCell;
use std::collections::{BTreeSet, HashMap, HashSet};
pub use traits::{Operation, Witness};
pub(crate) use traits::{callback_bounds, copied_callback};

#[derive(Clone, Copy, PartialEq)]
pub enum FmtCtor {
    Display,
    Debug,
    Usize,
    Binary,
    Octal,
    LowerHex,
    UpperHex,
    LowerExp,
    UpperExp,
}

enum DebugBuilder {
    Map(String),
    Struct(String),
}

pub enum FmtToken {
    Lit(String),
    Hole {
        position: u16,
        spec: Option<FmtSpec>,
    },
}

struct FmtOperands<'tcx> {
    // Rust evaluates the source tuple once, then constructs format arguments
    // from its fields. Several constructors can refer to the same field.
    values: Vec<&'tcx Expr<'tcx>>,
    field_by_ctor: Vec<usize>,
}

pub(crate) fn is_size_of(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.crate_name(id.krate).as_str() == "core"
        && tcx.opt_item_name(id) == Some(rustc_span::sym::size_of)
        && matches!(
            tcx.def_path_str(id).as_str(),
            "core::mem::size_of" | "std::mem::size_of"
        )
}

pub(crate) fn layout_bytes<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<u64> {
    if ty.has_non_region_param() || ty.has_aliases() {
        return None;
    }
    let env = ty::TypingEnv::fully_monomorphized();
    tcx.layout_of(env.as_query_input(ty))
        .ok()
        .map(|layout| layout.size.bytes())
}

enum ProjectedIntrinsic<'a> {
    RadixBits(&'a str),
    SizeOf,
}

// Radix formatting uses the unsigned bit pattern of the original width.
// Keep the conversion identical for concrete operands and projected witnesses.
pub(crate) fn radix_bits(ty: Ty<'_>, value: &str) -> Option<String> {
    match ty.kind() {
        ty::Uint(ty::UintTy::U64 | ty::UintTy::Usize) => Some(value.to_owned()),
        ty::Uint(ty::UintTy::U8 | ty::UintTy::U16 | ty::UintTy::U32)
        | ty::Int(ty::IntTy::I64 | ty::IntTy::Isize) => Some(format!("({value}).to_u64()")),
        ty::Int(ty::IntTy::I8) => Some(format!("({value}).to_u8().to_u64()")),
        ty::Int(ty::IntTy::I16) => Some(format!("({value}).to_u16().to_u64()")),
        ty::Int(ty::IntTy::I32) => Some(format!("({value}).to_u32().to_u64()")),
        _ => None,
    }
}

#[derive(Default)]
pub struct FmtSpec {
    pub fill: u32,
    pub align: u8,
    pub sign_plus: bool,
    pub zero_pad: bool,
    pub debug_hex_upper: Option<bool>,
    pub alternate: bool,
    pub width: Option<(bool, u16)>,
    pub precision: Option<u16>,
}

// Typeck results describe the generic HIR. Rebind type-bearing queries
// using the same rustc arguments that instantiated the signature.
struct Checked<'tcx> {
    raw: &'tcx TypeckResults<'tcx>,
    tcx: TyCtxt<'tcx>,
    args: Option<ty::GenericArgsRef<'tcx>>,
}

impl<'tcx> std::ops::Deref for Checked<'tcx> {
    type Target = TypeckResults<'tcx>;
    fn deref(&self) -> &Self::Target {
        self.raw
    }
}

impl<'tcx> Checked<'tcx> {
    fn instantiate<T: ty::TypeFoldable<TyCtxt<'tcx>> + Copy>(&self, value: T) -> T {
        let Some(args) = self.args else {
            return value;
        };
        let raw = ty::EarlyBinder::bind(self.tcx, value).instantiate(self.tcx, args);
        let ty = raw.skip_normalization();
        if ty.has_aliases() && args.has_non_region_param() && !ty.has_escaping_bound_vars() {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.raw.hir_owner.def_id);
            return self.tcx.try_normalize_erasing_regions(env, raw).unwrap_or(ty);
        }
        if ty.has_aliases() && !ty.has_non_region_param() && !ty.has_escaping_bound_vars() {
            return self
                .tcx
                .try_normalize_erasing_regions(ty::TypingEnv::fully_monomorphized(), raw)
                .unwrap_or(ty);
        }
        ty
    }
    fn expr_ty(&self, expr: &Expr<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.expr_ty(expr))
    }
    fn expr_ty_adjusted(&self, expr: &Expr<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.expr_ty_adjusted(expr))
    }
    fn pat_ty(&self, pat: &Pat<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.pat_ty(pat))
    }
    fn node_args(&self, site: hir::HirId) -> ty::GenericArgsRef<'tcx> {
        self.instantiate(self.raw.node_args(site))
    }
}

enum BoxFieldOp<'tcx> {
    Take,
    Replace(&'tcx Expr<'tcx>),
    Borrow { binding: String, call: String },
}

#[derive(Clone)]
enum PositionOp {
    Step(String),
    Skip(String),
    Rev(String),
}

#[derive(Clone)]
struct PipelinePosition {
    len: String,
    ops: Vec<PositionOp>,
    token: String,
    ordinal: String,
}

#[derive(Clone)]
struct SealedPosition {
    ordinal: String,
    len: String,
    construction_len: usize,
}

#[derive(Clone)]
struct ArrayChunks {
    source: String,
    len: String,
    width: u64,
    array_ty: String,
}

#[derive(Clone)]
struct MutableArrayChunk {
    source: String,
    width: u64,
    at: String,
    offset: Option<String>,
}

impl MutableArrayChunk {
    fn start(&self) -> String {
        let mut position = format!("{} * {}", self.at, self.width);
        if let Some(offset) = &self.offset {
            position = format!("({offset}) + ({position})");
        }
        position
    }

    fn lane(&self, index: u64) -> String {
        let mut position = self.start();
        if index != 0 {
            position.push_str(&format!(" + {index}"));
        }
        format!("{}[{position}]", self.source)
    }
}

#[derive(Clone)]
pub(super) struct MutableSliceChunk {
    pub source: String,
    pub width: String,
    pub at: String,
    pub window: Option<(String, String)>,
}

impl MutableSliceChunk {
    fn exact_window(&self) -> MutableRangeAlias {
        let start = format!("({})", self.start());
        MutableRangeAlias {
            base: self.source.clone(),
            end: format!("({start} + {})", self.width),
            start,
        }
    }

    pub(super) fn start(&self) -> String {
        let start = format!("{} * {}", self.at, self.width);
        if let Some((offset, _)) = &self.window {
            format!("({offset}) + ({start})")
        } else {
            start
        }
    }

    pub(super) fn position(&self, index: &str) -> String {
        format!("{} + {index}", self.start())
    }
}

#[derive(Clone)]
pub(super) struct MutableChunkedView {
    pub source: String,
    pub width: u64,
    pub len: String,
    pub offset: Option<String>,
}

impl MutableChunkedView {
    fn length(&self, tail: bool) -> String {
        let op = if tail { "%" } else { "/" };
        format!("({} {op} {})", self.len, self.width)
    }
}

#[derive(Clone)]
pub(super) struct MutableRangeAlias {
    pub base: String,
    pub start: String,
    pub end: String,
}

impl MutableRangeAlias {
    fn length(&self) -> String {
        format!("({} - {})", self.end, self.start)
    }
}

// Patterns, macro expansions and inlined closures can bind the same spelling.
// Keep the allocation for each binding even while its value is temporarily
// substituted in Lower::bindings.
#[derive(Default)]
struct LocalNames {
    by_id: HashMap<hir::HirId, String>,
    used: HashSet<String>,
}

impl LocalNames {
    fn name(&mut self, program: &Program<'_>, key: hir::HirId) -> String {
        if let Some(name) = self.by_id.get(&key) {
            return name.clone();
        }
        let mut base = program.types.tcx.hir_name(key).to_string();
        // Blood requires ASCII identifiers and reserves uppercase initials
        // for types. Keep generated names separate from user bindings.
        if let Some(first) = base.get_mut(..1) {
            first.make_ascii_lowercase();
        }
        if !plain_name(&base) || base == "_" {
            base = "local".into();
        }
        if base
            .strip_prefix("ba")
            .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_uppercase()))
            || base
                .strip_prefix("ignored")
                .is_some_and(|s| s.starts_with(|c: char| c.is_ascii_digit()))
        {
            base = format!("local_{base}");
        }
        if ident(&base) != base || base == "std" {
            base.push('_');
        }
        // Leave room for a disambiguator within Blood's 128-byte limit.
        base.truncate(116);
        let mut name = base.clone();
        let mut index = 1;
        while program.global_names.contains(&name) || !self.used.insert(name.clone()) {
            index += 1;
            name = format!("{base}_{index}");
        }
        self.by_id.insert(key, name.clone());
        name
    }
}

pub(super) struct RawByteSlice<'tcx> {
    pub source: &'tcx Expr<'tcx>,
    pub len: String,
}

#[derive(Clone, PartialEq, Eq)]
pub enum IteratorMethodKind {
    Collect,
    PrefixedCollect,
    OptionSlice,
    OptionSliceMut,
}

#[derive(Clone, PartialEq, Eq)]
pub struct IteratorMethod {
    pub kind: IteratorMethodKind,
    pub owner: String,
    pub name: String,
    pub arguments: Vec<String>,
}

pub enum CallbackImpl<'tcx> {
    Generated { parameters: Vec<String>, text: String },
    Inherited { receiver: Ty<'tcx> },
}

type ReverseZipCursor = (String, String, Vec<(String, bool)>);

pub struct Lower<'a, 'tcx> {
    program: &'a Program<'tcx>,
    tcx: TyCtxt<'tcx>,
    id: DefId,
    key: Key<'tcx>,
    check: Checked<'tcx>,
    pub effects: Effects,
    inline_depth: usize,
    inline_root: DefId,
    pub calls: Vec<Call<'tcx>>,
    external_element: Option<Ty<'tcx>>,
    pub external_impls: HashMap<(DefId, Ty<'tcx>), CallbackImpl<'tcx>>,
    pub operations: Vec<Operation<'tcx>>,
    pub visitor_operations: Vec<loan_operation::VisitorOperation>,
    // Callees of forwarding calls and what replaces their parameters.
    pub loan_forward: Vec<(Key<'tcx>, Vec<(String, String)>)>,
    pub iterator_methods: Vec<IteratorMethod>,
    pub concrete_witnesses: Vec<(DefId, Ty<'tcx>)>,
    pub open_trait_impls: RefCell<Vec<(DefId, Ty<'tcx>)>>,
    pub request: Option<Key<'tcx>>,
    pub fatal: bool,
    pub storable: std::collections::BTreeSet<String>,
    pub component_ops: Option<Vec<ComponentOp>>,
    pub component_calls: HashSet<usize>,
    pub chunk_loop_calls: HashSet<usize>,
    pub owned_slice_bounds: BTreeSet<(String, String)>,
    pub fused_iterator_params: RefCell<BTreeSet<u32>>,
    pub external_polls: RefCell<Vec<(String, String, Ty<'tcx>)>>,
    pub enumerate_blanket_rows: RefCell<Vec<rustc_span::def_id::DefId>>,
    pub fuse_blanket_rows: RefCell<Vec<DefId>>,
    pub method_witnesses: Vec<(rustc_span::Symbol, ty::GenericArgsRef<'tcx>)>,
    pub propagated_refs: RefCell<Vec<ty::TraitRef<'tcx>>>,
    pub open_witnesses: RefCell<Vec<(Key<'tcx>, ty::GenericArgsRef<'tcx>)>>,
    pub hidden_format_traits: HashSet<DefId>,
    pub propagation_edges: RefCell<Vec<(Key<'tcx>, ty::GenericArgsRef<'tcx>)>>,
    pub propagation_key_edges: RefCell<Vec<(Key<'tcx>, ty::GenericArgsRef<'tcx>)>>,
    pub state_methods: std::collections::BTreeMap<String, StateMethod>,
    pub loan_operations: BTreeSet<LoanOperation>,
    pub blocked: Option<String>,
    prologues: Vec<String>,
    pattern_guards: RefCell<Vec<String>>,
    or_pattern_depth: std::cell::Cell<u32>,
    bindings: HashMap<hir::HirId, String>,
    table_inputs: HashMap<hir::HirId, (DefId, String)>,
    tree_constructor: Option<hir::HirId>,
    expr_substitutions: HashMap<hir::HirId, String>,
    host_drop_spans: Vec<rustc_span::Span>,
    drop_defers: HashMap<hir::HirId, (String, rustc_span::Span)>,
    inlined_loan_constructors: HashSet<hir::HirId>,
    copied_capture: Option<DefId>,
    // Structured MIR getter whose Option<&T> is matched at the call site.
    borrowed_option_getter: Option<DefId>,
    chain_uses: HashSet<hir::HirId>,
    decimal_buffers: HashSet<hir::HirId>,
    local_names: RefCell<LocalNames>,
    origins: HashMap<hir::HirId, usize>,
    owned_arrays: HashMap<hir::HirId, usize>,
    slice_owners: HashSet<hir::HirId>,
    aliases: HashMap<hir::HirId, hir::HirId>,
    transparent_reference_places: HashSet<hir::HirId>,
    once_tails: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    local_closures: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    prefix_locals: HashMap<hir::HirId, (String, String)>,
    local_fn_closures: HashSet<hir::HirId>,
    pub default_reductions: HashSet<(DefId, u32)>,
    byte_buffer_casts: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    snapshot_slice_conversions: HashSet<hir::HirId>,
    byte_cursors: HashMap<hir::HirId, ByteCursor>,
    byte_const_sources: HashMap<hir::HirId, (String, String)>,
    raw_byte_slices: HashMap<hir::HirId, RawByteSlice<'tcx>>,
    chunk_starts: HashMap<hir::HirId, String>,
    chunk_origins: HashMap<hir::HirId, slice_origin::ChunkOrigin<'tcx>>,
    successors: HashMap<hir::HirId, successors::Successors>,
    mapped_poll: Option<mapped_exact::Poll>,
    lazy_iterators: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    chars_snapshots: HashSet<hir::HirId>,
    char_cursors: HashMap<hir::HirId, text::CharCursor>,
    text_splits: HashSet<hir::HirId>,
    pipeline_positions: HashMap<String, PipelinePosition>,
    // Pipelines that consume owned vector items by moving every item out.
    // Their item is owned rather than a copied view.
    owned_move_items: HashSet<hir::HirId>,
    // Set while a reduce() terminal consumes an iterator chain: hash
    // container iteration is only exact when the consuming terminal is
    // provably independent of iteration order. The for-loop path never sets
    // this, so `for` over hash containers stays rejected.
    hash_reduce: u32,
    sealed_positions: HashMap<String, SealedPosition>,
    symbolic_rows: HashMap<hir::HirId, symbolic_rows::Rows>,
    array_chunks: HashMap<hir::HirId, ArrayChunks>,
    mutable_array_chunks: HashMap<hir::HirId, MutableArrayChunk>,
    mutable_slice_chunks: HashMap<hir::HirId, MutableSliceChunk>,
    prepared_chunks: HashMap<hir::HirId, (MutableSliceChunk, String)>,
    repeat_input: Option<hir::HirId>,
    directed: directional::Cursors,
    counted_loans: HashMap<hir::HirId, counted_loan::Loan>,
    // Active reverse zip cursors dissolved into countdown loops: cursor local
    // -> (index variable, ordered leaf access). Inner next() calls inside the
    // loop body consume the same countdown.
    rev_zip_cursors: HashMap<hir::HirId, ReverseZipCursor>,
    mutable_array_views: HashMap<hir::HirId, MutableChunkedView>,
    mutable_tail_views: HashMap<hir::HirId, MutableChunkedView>,
    mutable_range_aliases: HashMap<hir::HirId, MutableRangeAlias>,
    byte_order_calls: HashMap<hir::HirId, byte_order::SliceIo>,
    format_adapters: format_adapter::Scoped,
    indexed_reborrows: HashMap<hir::HirId, (MutableRangeAlias, Vec<String>)>,
    // Locals whose Rust type is a mutable unit reference and whose value is
    // the one-element mutable slice representation (bound from a matched or
    // unwrapped view, never a plain reborrow).
    unit_view_locals: HashSet<hir::HirId>,
    // While lowering the input of a Deref witness the unadjusted parameter
    // value is exactly what the witness consumes; the adjustment is handled
    // by the witness call itself.
    suppress_deref_adjust_error: bool,
    text_views: HashSet<String>,
    own_text_views: bool,
    writebacks: Vec<ActiveWriteback>,
    payload_stores: HashMap<hir::HirId, String>,
    element_consumer: Option<hir::HirId>,
    loan_receivers: HashMap<hir::HirId, String>,
    tree_call_fields: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    visit_reads: HashSet<hir::HirId>,
    hash_orders: HashMap<hir::HirId, String>,
    indexed_steps: HashMap<hir::HirId, map_tree::Step<'tcx>>,
    map_steps: HashMap<hir::HirId, map_cursor::Step<'tcx>>,
    tree_steps: HashMap<hir::HirId, tree_cursor::Step<'tcx>>,
    tree_cursors: HashSet<hir::HirId>,
    // Locals bound to the materialized content of a branch-projection
    // take+unwrap: their Rust type is a Box but the blood value is the bare
    // struct, so reboxing and as_mut erasure are exact only for these.
    erased_boxes: HashSet<hir::HirId>,
    temporary_loan_roots: HashMap<hir::HirId, String>,
    return_arms: HashSet<hir::HirId>,
    wrapper_aliases: HashMap<hir::HirId, String>,
    loan_claimed: bool,
    suppress_box_copy: bool,
    in_closure: bool,
    closure_output: Option<Ty<'tcx>>,
    guard_effects: usize,
    option_snapshot: bool,
    tail_option_closure: bool,
    closure_result_value: bool,
    loop_depth: usize,
    loop_labels: HashMap<hir::HirId, usize>,
    while_exit: Option<(usize, Option<String>)>,
    fmt_target: Option<(hir::HirId, String)>,
    fmt_aliases: HashSet<hir::HirId>,
    fmt_lets: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    fmt_debug_builders: HashMap<hir::HirId, DebugBuilder>,
    fmt_enum_constraints: HashMap<hir::HirId, Vec<u128>>,
    forwarded_format_args: HashSet<hir::HirId>,
    terminated_blocks: HashSet<hir::HirId>,
    // Expressions whose Result leaves the function: only these ride the fail
    // channel, every other Result is a std.Result value.
    result_exits: HashSet<hir::HirId>,
    // Results whose consumer handles the raw channel form.
    raw_results: HashSet<hir::HirId>,
    // Hoisted match subject for `binding @ structural` desugaring, with the
    // prologue lines each arm needs before its body.
    // Non-local calls lowered to a std.Result value instead of a fail channel.
    std_results: HashSet<hir::HirId>,
    // The call whose generic success payload is a slice stored as a snapshot.
    stored_payload: Option<(hir::HirId, u32)>,
    at_subject: RefCell<Option<(String, bool)>>,
    at_prologues: RefCell<Vec<String>>,
}

// Only discard operands that Rust itself short-circuits, including
// target-specific code guarded by a macro-expanded cfg! literal.
fn literal_condition(expr: &Expr<'_>) -> Option<bool> {
    match expr.kind {
        E::Lit(lit) if let LitKind::Bool(value) = lit.node => Some(value),
        E::DropTemps(inner) | E::Use(inner, _) => literal_condition(inner),
        E::Unary(UnOp::Not, inner) => Some(!literal_condition(inner)?),
        E::Binary(op, left, right) => match (op.node.as_str(), literal_condition(left)?) {
            ("&&", false) => Some(false),
            ("||", true) => Some(true),
            ("&&" | "||", _) => literal_condition(right),
            _ => None,
        },
        _ => None,
    }
}

fn definite_divergence(expr: &Expr<'_>) -> bool {
    match expr.kind {
        E::Ret(_) => true,
        E::Block(body, _) => {
            body.stmts.iter().any(|stmt| match stmt.kind {
                StmtKind::Expr(x) | StmtKind::Semi(x) => definite_divergence(x),
                StmtKind::Let(_) | StmtKind::Item(_) => false,
            }) || body.expr.is_some_and(definite_divergence)
        }
        E::If(cond, yes, no) => match literal_condition(cond) {
            Some(true) => definite_divergence(yes),
            Some(false) => no.is_some_and(|no| definite_divergence(no)),
            None => no.is_some_and(|no| definite_divergence(yes) && definite_divergence(no)),
        },
        E::DropTemps(inner) | E::Use(inner, _) => definite_divergence(inner),
        _ => false,
    }
}

fn result_exits<'tcx>(body: &'tcx Expr<'tcx>) -> HashSet<hir::HirId> {
    #[derive(Default)]
    struct Exits(HashSet<hir::HirId>);
    impl Exits {
        fn tail(&mut self, e: &Expr<'_>) {
            self.0.insert(e.hir_id);
            match e.kind {
                E::Block(block, _) => {
                    if let Some(tail) = block.expr {
                        self.tail(tail);
                    }
                }
                E::If(_, yes, no) => {
                    self.tail(yes);
                    if let Some(no) = no {
                        self.tail(no);
                    }
                }
                E::Match(_, arms, source) if !matches!(source, MatchSource::TryDesugar(_)) => {
                    arms.iter().for_each(|arm| self.tail(arm.body));
                }
                E::DropTemps(inner) | E::Use(inner, _) => self.tail(inner),
                _ => (),
            }
        }
    }
    impl<'tcx> intravisit::Visitor<'tcx> for Exits {
        fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
            if let E::Ret(Some(value)) = e.kind {
                self.tail(value);
            }
            intravisit::walk_expr(self, e);
        }
    }
    let mut exits = Exits::default();
    exits.tail(body);
    intravisit::Visitor::visit_expr(&mut exits, body);
    exits.0
}

// Matching an exclusive Option by value in Blood copies its payload.
// Restrict this to records of scalar fields and arrays of the same item
// and length as the returned window. Rust Clone is dispatched separately.
pub(super) fn array_state<'tcx>(
    types: &crate::types::Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> Option<(hir::HirId, Ty<'tcx>)> {
    fn record<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, array: Ty<'tcx>, depth: u8) -> bool {
        let ty::Adt(def, args) = *ty.kind() else { return false };
        if depth > 8 || !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx) {
            return false;
        }
        let mut has_array = false;
        for field in def.all_fields() {
            let field = field.ty(tcx, args).skip_normalization();
            if field == array || record(tcx, field, array, depth + 1) {
                has_array = true;
            } else if !field.is_primitive() || wide_int(field) {
                return false;
            }
        }
        has_array
    }
    let tcx = types.tcx;
    let array = types.option_payload(output)?;
    let ty::Array(item, length) = *array.kind() else { return None };
    let ty::Alias(_, alias) = item.kind() else { return None };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else { return None };
    if !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
        || !matches!(length.kind(), ty::ConstKind::Param(_))
    {
        return None;
    }
    let E::Match(head, [_, some], MatchSource::Normal) = body.value.peel_blocks().kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = head.kind else {
        return None;
    };
    let PatKind::TupleStruct(_, [inner], _) = some.pat.kind else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else { return None };
    let check = tcx.typeck_body(body.id());
    let payload = types.option_payload(check.expr_ty(place))?;
    record(tcx, payload, array, 0).then_some((key, item))
}

// Every successful return borrows an indexed element of a deque owned
// by the receiver. An immutable local can keep the result across cursor
// writes. Rust's borrow checker prevents writes to that element.
pub(super) fn deque_snapshot<'tcx>(
    types: &crate::types::Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    item: Ty<'tcx>,
) -> bool {
    deque_exits(types, body, item, true)
}

fn deque_exits<'tcx>(
    types: &crate::types::Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    item: Ty<'tcx>,
    forward: bool,
) -> bool {
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let [param, ..] = body.params else { return false };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else { return false };
    let receiver = |e: &Expr<'tcx>| {
        matches!(e.kind, E::Path(ref path) if check.qpath_res(path, e.hir_id) == Res::Local(root))
    };
    let owned_deque = |e: &Expr<'tcx>| {
        matches!(e.kind, E::Field(base, _) if receiver(base))
            && matches!(check.expr_ty(e).kind(), ty::Adt(def, args)
                if tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                    && types.global_allocator(args) && args.type_at(0) == item)
    };
    let mut pending = result_exits(body.value);
    let mut indexed = false;
    while let Some(id) = pending.iter().next().copied() {
        pending.remove(&id);
        let hir::Node::Expr(expr) = tcx.hir_node(id) else { return false };
        match expr.kind {
            E::Block(block, None) if block.expr.is_some() && !block.targeted_by_break => (),
            E::If(_, _, Some(_)) | E::DropTemps(_) | E::Use(_, _) => (),
            E::Path(ref path) => match check.qpath_res(path, id) {
                Res::Local(key)
                    if let hir::Node::LetStmt(local) = tcx.parent_hir_node(key)
                        && matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
                        && let Some(init) = local.init =>
                {
                    pending.extend(result_exits(init));
                }
                Res::Def(hir::def::DefKind::Ctor(..), ctor)
                    if tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone) => (),
                _ => return false,
            },
            E::MethodCall(_, base, [at], _) if check.expr_ty(at) == tcx.types.usize => {
                let Some(method) = check.type_dependent_def_id(id) else { return false };
                if tcx.trait_of_assoc(method).is_some() {
                    return false;
                }
                let get = tcx.crate_name(method.krate).as_str() == "alloc"
                    && tcx.item_name(method).as_str() == "get"
                    && owned_deque(base);
                // Follow one inherent forwarding call on this receiver. The
                // target must itself return checked deque elements on all exits.
                let forwarded = forward && receiver(base)
                    && method.as_local().and_then(|local| tcx.hir_maybe_body_owned_by(local))
                        .is_some_and(|target| deque_exits(types, target, item, false));
                if !get && !forwarded {
                    return false;
                }
                indexed = true;
            }
            E::Call(callee, [arg]) => {
                let ty::FnDef(method, _) = *check.expr_ty(callee).kind() else { return false };
                if tcx.is_lang_item(method, crate::LangItem::TryTraitFromResidual) {
                    continue;
                }
                if tcx.is_lang_item(tcx.parent(method), crate::LangItem::OptionSome)
                    && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = arg.kind
                    && let E::Index(buffer, at, _) = place.kind
                    && check.expr_ty(at) == tcx.types.usize
                    && check.expr_ty(place) == item
                    && owned_deque(buffer)
                {
                    indexed = true;
                } else {
                    return false;
                }
            }
            _ => return false,
        }
    }
    indexed
}

// Elision ties a method's output to &self even when it only returns promoted
// arrays. Rust has already checked that these borrows can leave the function.
// Require static storage on every exit, including explicit early returns.
pub(super) fn returns_static_slice<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &hir::Body<'tcx>,
    output: Ty<'tcx>,
) -> bool {
    use hir::def::DefKind;
    if !matches!(output.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice()) {
        return false;
    }
    let check = tcx.typeck(body.id().hir_id.owner.def_id);
    let mut found = false;
    for id in result_exits(body.value) {
        let expr = tcx.hir_expect_expr(id);
        // result_exits includes both the control flow and its individual tails.
        match expr.kind {
            E::Block(_, None) | E::If(..) | E::DropTemps(_) | E::Use(..) | E::Ret(_) => continue,
            E::Match(_, _, source) if !matches!(source, MatchSource::TryDesugar(_)) => continue,
            _ if check.expr_ty(expr).is_never() => continue,
            _ => (),
        }
        let source = expr.peel_borrows();
        let is_static = match source.kind {
            E::Array(_) | E::Repeat(..) => true,
            E::Lit(lit) => matches!(lit.node, LitKind::ByteStr(..)),
            E::Path(ref path) => matches!(
                check.qpath_res(path, source.hir_id),
                Res::Def(DefKind::Const | DefKind::Static { .. }, id) if !tcx.is_mutable_static(id)
            ),
            _ => false,
        };
        if !is_static {
            return false;
        }
        found = true;
    }
    found
}

fn block(lines: &[String]) -> String {
    format!("{{\n    {}\n}}", lines.join("\n").replace('\n', "\n    "))
}

// Blood orders tuples lexicographically like Rust for these scalar
// representations. Wide integers use pairs of limbs instead.
fn tuple_orderable(ty: Ty<'_>) -> bool {
    if ty.is_unit() || ty.is_bool() || (ty.is_numeric() && !wide_int(ty)) {
        return true;
    }
    matches!(ty.kind(), ty::Tuple(fields)
        if !fields.is_empty() && fields.iter().all(|field| tuple_orderable(field)))
}

fn plain_name(value: &str) -> bool {
    value.starts_with(|c: char| c.is_ascii_lowercase() || c == '_')
        && value.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn with_setup(mut lines: Vec<String>, result: String) -> String {
    if lines.is_empty() {
        return result;
    }
    lines.push(result);
    block(&lines)
}

fn string_literal(text: &str) -> Code {
    // Rust string data is never Blood source interpolation. Use the same
    // escaping as format template fragments, including $$ for a literal $.
    Ok(format!("\"{}\"", Lower::fmt_escape(text)))
}

fn literal(lit: &hir::Lit) -> Code {
    match lit.node {
        LitKind::Int(n, _) => Ok(n.get().to_string()),
        LitKind::Float(n, _) => {
            let mut value = n.to_string().replace('_', "");
            if value.ends_with('.') {
                value.push('0');
            }
            if !value.contains(['.', 'e', 'E']) {
                value.push_str(".0");
            }
            Ok(value)
        }
        LitKind::Byte(n) => Ok(n.to_string()),
        LitKind::Char(c) => Ok((c as u32).to_string()),
        LitKind::Bool(b) => Ok(b.to_string()),
        LitKind::Str(s, _) => string_literal(s.as_str()),
        LitKind::ByteStr(bytes, _) => {
            // b".." is &'static [u8; N] in Rust; array literals coerce to
            // slices at typed positions in Blood.
            let inner = bytes
                .as_byte_str()
                .iter()
                .map(|b| format!("{b}u8"))
                .collect::<Vec<_>>()
                .join(", ");
            Ok(format!("[{inner}]"))
        }
        _ => Err("literal".into()),
    }
}

fn wide_pattern_literal(lit: &hir::Lit, negated: bool) -> Code {
    let LitKind::Int(value, _) = lit.node else {
        return Err("128-bit pattern".into());
    };
    let bits = if negated {
        0u128.wrapping_sub(value.get())
    } else {
        value.get()
    };
    Ok(format!("({}u64, {}u64)", bits as u64, (bits >> 64) as u64))
}

pub(super) fn scalar_default(ty: Ty<'_>) -> Option<&'static str> {
    match ty.kind() {
        ty::Bool => Some("false"),
        _ if wide_int(ty) => Some("(0u64, 0u64)"),
        ty::Char | ty::Int(_) | ty::Uint(_) => Some("0"),
        ty::Float(_) => Some("0.0"),
        _ => None,
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub fn new(program: &'a Program<'tcx>, key: Key<'tcx>) -> Self {
        let id = key.id;
        let tcx = program.types.tcx;
        let mut origins = HashMap::new();
        let mut owned_arrays = HashMap::new();
        let mut bindings = HashMap::new();
        let mut local_names = LocalNames::default();
        for (param, _) in &program.functions[&key].params {
            local_names
                .used
                .insert(param.trim_start_matches("r#").into());
        }
        if program.functions[&key].returned_closure
            && let Some((_, inner)) = crate::program::returned_closure(tcx, id)
        {
            let params = &program.functions[&key].params;
            let outer = params.len() - inner.params.len();
            for (param, (name, _)) in inner.params.iter().zip(&params[outer..]) {
                if let PatKind::Binding(_, binding, _, _) = param.pat.kind {
                    local_names.by_id.insert(binding, name.clone());
                }
            }
        }
        let mut prologues = Vec::new();
        let mut expr_substitutions = HashMap::new();
        if let Some(cursor) = &program.functions[&key].cursor {
            expr_substitutions.insert(cursor.read, program.functions[&key].params[1].0.clone());
        }
        if let Some(loan) = &program.functions[&key].record_loan {
            expr_substitutions.insert(loan.site, loan.value.clone());
        }
        let sig = normalized_signature(tcx, key).expect("only lower validated signatures");
        for (i, param) in tcx
            .hir_body_owned_by(id.expect_local())
            .params
            .iter()
            .enumerate()
        {
            if let PatKind::Binding(mode, binding, _, _) = param.pat.kind {
                if let Some(length) = program.functions[&key].array_len_guards.get(&i) {
                    let source = &program.functions[&key].params[i].0;
                    prologues.push(format!(
                        "assert {source}.len() == BaConst_usize.value<{length}>()"
                    ));
                    owned_arrays.insert(binding, i);
                }
                let ty = sig.inputs()[i];
                let rebindable_shared = mode == hir::BindingMode::MUT
                    && (crate::types::shared_str(ty) || crate::types::shared_slice(ty));
                if program.functions[&key].record_loan.as_ref().is_some_and(|loan| loan.input == i) {
                    let source = &program.functions[&key].params[i].0;
                    prologues.push(format!("assert {source}.len() == 1"));
                    bindings.insert(binding, format!("{source}[0]"));
                } else if rebindable_shared {
                    let local = local_names.name(program, binding);
                    let source = program.functions[&key].params[i].0.clone();
                    let (mapped, init) = if crate::types::shared_str(ty) {
                        // A pattern argument can rebind the receiver. Keep
                        // the binding owned if it can escape in a snapshot.
                        if program.functions[&key].snapshot_text {
                            ("str".into(), format!("{source}.clone()"))
                        } else {
                            ("view str".into(), source)
                        }
                    } else {
                        let mapped = program
                            .types
                            .signature_type(ty)
                            .expect("validated shared reference parameter");
                        (mapped, source)
                    };
                    prologues.push(format!("let {local}: {mapped} = {init}"));
                    bindings.insert(binding, local);
                } else {
                    bindings.insert(binding, program.functions[&key].params[i].0.clone());
                }
                if ty.is_ref()
                    || program
                        .types
                        .unsafe_outparams
                        .get(&id)
                        .is_some_and(|indexes| key.args.is_none() && indexes.contains(&i))
                {
                    origins.insert(binding, i);
                }
            }
        }
        let mut byte_cursors = HashMap::new();
        if let Some(index) = program.functions[&key].byte_cursor_input
            && let Some(param) = tcx.hir_body_owned_by(id.expect_local()).params.get(index)
            && let PatKind::Binding(_, binding, _, None) = param.pat.kind
        {
            let buffer = program.functions[&key].params[index].0.clone();
            let cursor_input = program.functions[&key].params[index + 1].0.clone();
            let cursor = local_names.name(program, binding);
            prologues.push(format!("let {cursor}: i64 = {cursor_input}"));
            byte_cursors.insert(binding, ByteCursor { buffer, cursor });
            bindings.remove(&binding);
        }
        Self {
            program,
            tcx,
            id,
            key,
            check: Checked {
                raw: tcx.typeck(id.expect_local()),
                tcx,
                args: key.args.or_else(|| {
                    program.functions[&key].field_slice.as_ref().map(|view| view.args)
                }),
            },
            effects: program.functions[&key].effects.clone(),
            inline_depth: 0,
            inline_root: id,
            bindings,
            table_inputs: HashMap::new(),
            tree_constructor: None,
            expr_substitutions,
            host_drop_spans: Vec::new(),
            drop_defers: HashMap::new(),
            inlined_loan_constructors: HashSet::new(),
            copied_capture: None,
            borrowed_option_getter: None,
            chain_uses: HashSet::new(),
            decimal_buffers: HashSet::new(),
            local_names: RefCell::new(local_names),
            origins,
            owned_arrays,
            slice_owners: HashSet::new(),
            aliases: HashMap::new(),
            transparent_reference_places: HashSet::new(),
            once_tails: HashMap::new(),
            local_closures: HashMap::new(),
            prefix_locals: HashMap::new(),
            local_fn_closures: HashSet::new(),
            default_reductions: HashSet::new(),
            byte_buffer_casts: HashMap::new(),
            snapshot_slice_conversions: HashSet::new(),
            byte_cursors,
            byte_const_sources: HashMap::new(),
            raw_byte_slices: HashMap::new(),
            chunk_starts: HashMap::new(),
            chunk_origins: HashMap::new(),
            successors: HashMap::new(),
            mapped_poll: None,
            lazy_iterators: HashMap::new(),
            chars_snapshots: HashSet::new(),
            char_cursors: HashMap::new(),
            text_splits: HashSet::new(),
            pipeline_positions: HashMap::new(),
            owned_move_items: HashSet::new(),
            hash_reduce: 0,
            sealed_positions: HashMap::new(),
            symbolic_rows: HashMap::new(),
            array_chunks: HashMap::new(),
            mutable_array_chunks: HashMap::new(),
            mutable_slice_chunks: HashMap::new(),
            prepared_chunks: HashMap::new(),
            repeat_input: None,
            directed: directional::Cursors::default(),
            counted_loans: HashMap::new(),
            rev_zip_cursors: HashMap::new(),
            mutable_array_views: HashMap::new(),
            mutable_tail_views: HashMap::new(),
            mutable_range_aliases: HashMap::new(),
            byte_order_calls: HashMap::new(),
            format_adapters: Default::default(),
            indexed_reborrows: HashMap::new(),
            unit_view_locals: HashSet::new(),
            suppress_deref_adjust_error: false,
            text_views: HashSet::new(),
            own_text_views: false,
            writebacks: Vec::new(),
            payload_stores: HashMap::new(),
            element_consumer: None,
            loan_receivers: HashMap::new(),
            tree_call_fields: HashMap::new(),
            visit_reads: HashSet::new(),
            hash_orders: HashMap::new(),
            indexed_steps: HashMap::new(),
            map_steps: HashMap::new(),
            tree_steps: HashMap::new(),
            tree_cursors: HashSet::new(),
            erased_boxes: HashSet::new(),
            temporary_loan_roots: HashMap::new(),
            return_arms: HashSet::new(),
            wrapper_aliases: HashMap::new(),
            loan_claimed: false,
            suppress_box_copy: false,
            calls: Vec::new(),
            external_element: None,
            external_impls: HashMap::new(),
            operations: Vec::new(),
            visitor_operations: Vec::new(),
            loan_forward: Vec::new(),
            concrete_witnesses: Vec::new(),
            open_trait_impls: RefCell::new(Vec::new()),
            request: None,
            fatal: false,
            storable: Default::default(),
            component_ops: None,
            component_calls: Default::default(),
            chunk_loop_calls: Default::default(),
            owned_slice_bounds: Default::default(),
            fused_iterator_params: RefCell::new(BTreeSet::new()),
            external_polls: RefCell::new(Vec::new()),
            enumerate_blanket_rows: RefCell::new(Vec::new()),
            fuse_blanket_rows: RefCell::new(Vec::new()),
            iterator_methods: Vec::new(),
            method_witnesses: Vec::new(),
            propagated_refs: RefCell::new(Vec::new()),
            open_witnesses: RefCell::new(Vec::new()),
            hidden_format_traits: HashSet::new(),
            propagation_edges: RefCell::new(Vec::new()),
            propagation_key_edges: RefCell::new(Vec::new()),
            state_methods: Default::default(),
            loan_operations: Default::default(),
            blocked: None,
            prologues,
            pattern_guards: RefCell::new(Vec::new()),
            or_pattern_depth: std::cell::Cell::new(0),
            in_closure: false,
            closure_output: None,
            guard_effects: 0,
            option_snapshot: false,
            tail_option_closure: false,
            closure_result_value: false,
            loop_depth: 0,
            loop_labels: HashMap::new(),
            while_exit: None,
            fmt_target: None,
            fmt_aliases: HashSet::new(),
            fmt_lets: Default::default(),
            fmt_debug_builders: Default::default(),
            fmt_enum_constraints: Default::default(),
            forwarded_format_args: HashSet::new(),
            terminated_blocks: HashSet::new(),
            result_exits: result_exits(tcx.hir_body_owned_by(id.expect_local()).value),
            raw_results: HashSet::new(),
            std_results: HashSet::new(),
            stored_payload: None,
            at_subject: RefCell::new(None),
            at_prologues: RefCell::new(Vec::new()),
        }
    }

    fn ty(&self, ty: Ty<'tcx>) -> Code {
        if let Some(buffer) = &self.program.functions[&self.key].buffer
            && ty.ty_adt_def().is_some_and(|d| d.did() == buffer.record)
        {
            return Ok(buffer.ty.clone());
        }
        if let Some((id, name)) = &self.program.functions[&self.key].text_record {
            let inner = self.program.types.option_payload(ty);
            if inner.unwrap_or(ty).ty_adt_def().is_some_and(|def| def.did() == *id) {
                return Ok(if inner.is_some() { format!("Option<{name}>") } else { name.clone() });
            }
        }
        if let ty::Param(param) = ty.kind()
            && self.program.functions[&self.key]
                .text_queries
                .contains(&param.index)
        {
            return Ok("str".into());
        }
        self.program.types.blood(ty)
    }

    fn constructor_param_slice(&self, ty: Ty<'tcx>, field: &hir::ExprField<'_>) -> bool {
        let ty::Adt(def, args) = *ty.kind() else {
            return false;
        };
        let Some(field_def) = def.all_fields().find(|item| item.name == field.ident.name) else {
            return false;
        };
        let field_ty = self
            .tcx
            .type_of(field_def.did)
            .instantiate_identity()
            .skip_normalization();
        let ty::Param(param) = field_ty.kind() else {
            return false;
        };
        crate::types::shared_slice_through_refs(args.type_at(param.index as usize))
    }

    fn box_operation(&self, fun: &Expr<'tcx>, def: ty::AdtDef<'tcx>, name: &str) -> Option<()> {
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let imp = self.tcx.impl_of_assoc(id)?;
        (matches!(fun.kind, E::Path(_))
            && def.is_box()
            && !id.is_local()
            && id.krate == def.did().krate
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.type_of(imp).instantiate_identity().skip_normalization().is_box()
            && self.tcx.item_name(id).as_str() == name)
            .then_some(())
    }

    fn constructor_argument(&self, expr: &Expr<'tcx>) -> bool {
        let hir::Node::Expr(parent) = self.tcx.parent_hir_node(expr.hir_id) else {
            return false;
        };
        let E::Call(fun, _) = parent.kind else {
            return false;
        };
        matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
            if matches!(self.tcx.def_kind(*id), DefKind::Ctor(..)))
    }

    fn constructor_name(&self, expr: &Expr<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        if let Some(view) = &function.field_slice && view.nested_holder(expr.hir_id) {
            return view.output_type(&self.program.types, self.check.expr_ty(expr));
        }
        if function.output_constructor == Some(expr.hir_id)
            || function.variant_output.as_ref().is_some_and(|proof| proof.constructs(expr.hir_id))
            || function.field_slice.as_ref().is_some_and(|view| view.constructor() == Some(expr.hir_id))
        {
            return Ok(function.output.clone());
        }
        self.constructor_ty(self.check.expr_ty(expr))
    }

    fn constructor_ty(&self, ty: Ty<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        if function.snapshot_borrows && self.program.types.shared_borrowed_output(ty) {
            return self.program.types.snapshot_type(ty);
        }
        if self.program.types.mutable_view_output(ty) {
            return self.program.types.mutable_view_type(ty);
        }
        if self.program.types.is_partial_view(ty) {
            if self.program.types.exclusive_loan(ty).is_some() {
                return Err("construction of an exclusive view would detach its loan".into());
            }
            return self.program.types.partial_view_type(ty);
        }
        self.ty(ty)
    }

    fn direct_null_mut(&self, expr: &Expr<'tcx>) -> bool {
        matches!(expr.kind, E::Call(fun, [])
            if matches!(fun.kind, E::Path(_))
            && self.check.expr_adjustments(expr).is_empty()
            && matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                if !id.is_local() && self.tcx.crate_name(id.krate).as_str() == "core"
                && matches!(self.tcx.def_path_str(id).as_str(),
                    "core::ptr::null_mut" | "std::ptr::null_mut")))
    }

    // A constructor for a partial view may omit a field only when the value
    // placed there is statically empty: no payload exists to drop or observe.
    // Accepting only chains of constructors keeps the proof effect-free; a
    // unit variant of a type with its own Drop impl is still not empty.
    fn representation_empty_expr(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let mut value = expr;
        while let E::DropTemps(inner) = value.kind {
            value = inner;
        }
        let ty = self.check.expr_ty(value);
        if ty.needs_drop(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id)) {
            return false;
        }
        // format_args!("") is the empty formatting template: it references no
        // value and its only observable output is empty text. rustc marks the
        // type with the format_arguments lang item; use that identity rather
        // than a crate or path name.
        if let ty::Adt(def, _) = ty.kind()
            && self
                .tcx
                .is_lang_item(def.did(), crate::LangItem::FormatArguments)
            && let Some((tokens, ctors, _)) = self.fmt_parse_write(value)
        {
            return ctors.is_empty()
                && tokens
                    .iter()
                    .all(|token| matches!(token, FmtToken::Lit(text) if text.is_empty()));
        }
        match value.kind {
            E::Path(ref path) => matches!(
                self.check.qpath_res(path, value.hir_id),
                Res::Def(DefKind::Ctor(..), ctor)
                    if self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionNone)
            ),
            E::Tup(items) => items.iter().all(|item| self.representation_empty_expr(item)),
            E::Call(fun, args) if let E::Path(ref path) = fun.kind
                && let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, fun.hir_id)
                && self.tcx.def_kind(self.tcx.parent(ctor)) == DefKind::Struct =>
            {
                args.iter().all(|arg| self.representation_empty_expr(arg))
            }
            _ => false,
        }
    }

    // Rust evaluates the overrides in source order, then the base (even if
    // every field was supplied). A fresh, owned base can be updated in place
    // when dropping its overwritten fields cannot invoke user code.
    fn struct_update(
        &mut self,
        ty: Ty<'tcx>,
        fields: &'tcx [hir::ExprField<'tcx>],
        base: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty::Adt(def, _) = *ty.kind() else {
            return Err("struct update type".into());
        };
        let types = &self.program.types;
        // A non-Copy update on a place constructs a fresh record. Explicit
        // fields are evaluated below, and update_fields checks each
        // inherited field, so the old record need not itself be cloneable.
        let fieldwise = !types.is_copy(ty)
            && self.update_place(base)
            && !types.is_partial_view(ty)
            && !def.has_dtor(self.tcx);
        if !def.is_struct()
            || !def.did().is_local()
            || def.non_enum_variant().ctor.is_some()
            || self.check.expr_ty(base) != ty
            || types.borrowed(ty)
            || (!fieldwise && !types.cloneable_data(ty))
            || ty
                .walk()
                .filter_map(|arg| arg.as_type())
                .any(|t| matches!(t.kind(), ty::Param(_)) && !types.is_copy(t))
        {
            return Err(format!("unsupported struct update {ty}"));
        }
        let name = self.constructor_ty(ty)?;
        let mut lines = Vec::new();
        let mut overrides = Vec::new();
        for field in fields {
            let field_ty = self.check.expr_ty_adjusted(field.expr);
            if field_ty.is_ref() || wide_int(field_ty) {
                return Err(format!("unsupported struct update field {field_ty}"));
            }
            let key = ident(field.ident.name);
            let temp = self.unique_local(format!(
                "new_{}_{}",
                field.ident.name,
                field.hir_id.local_id.as_u32()
            ));
            let value = self.value(field.expr)?;
            lines.push(format!("let {temp}: {} = {value}", self.ty(field_ty)?));
            overrides.push((key, temp));
        }
        let result = self.unique_local(format!("updated{}", base.hir_id.local_id.as_u32()));
        let initial = if self.update_place(base) {
            let place = self.expr(base)?;
            if !types.is_copy(ty) {
                let value = self.update_fields(ty, base, &place, &overrides)?;
                return Ok(with_setup(lines, value));
            }
            format!("({place}).clone()")
        } else if let E::Call(fun, []) = base.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_diagnostic_item(sym::default_fn, id)
            && self.derived_struct_default(ty)
        {
            self.with_callee(fun, |lower| lower.update_default(ty, id))?
        } else {
            if !matches!(base.kind, E::Call(..) | E::MethodCall(..) | E::Struct(..)) {
                return Err("computed struct update place".into());
            }
            self.value(base)?
        };
        lines.push(format!("let {result}: {name} = {initial}"));
        for (key, temp) in overrides {
            lines.push(format!("{result}.{key} = {temp}"));
        }
        lines.push(format!("move {result}"));
        Ok(block(&lines))
    }

    // A non-Copy base may remain usable, or even be partially moved already.
    // Read only inherited fields. Rust forbids using a moved field again
    // until it has been reinitialized, but other fields remain accessible.
    fn update_fields(
        &self,
        ty: Ty<'tcx>,
        base: &Expr<'tcx>,
        place: &str,
        overrides: &[(String, String)],
    ) -> Code {
        let ty::Adt(def, args) = *ty.kind() else {
            return Err("struct update type".into());
        };
        let types = &self.program.types;
        let mut entries = Vec::new();
        for field in def.all_fields() {
            let key = ident(field.name);
            if let Some((_, value)) = overrides.iter().find(|(name, _)| *name == key) {
                entries.push(format!("{key}: {value}"));
                continue;
            }
            let inner = field.ty(self.tcx, args).skip_normalization();
            // Transfer the original allocation after all overrides ran. The
            // empty replacement has no elements or user-visible destructor.
            if matches!(base.kind, E::Path(_))
                && self.check.expr_adjustments(base).is_empty()
                && types.vec_element(inner).is_some()
                && !types.borrowed(inner)
                && types.snapshot_cloneable_data(inner)
                && !types.has_observable_drop(inner, ty::TypingEnv::post_analysis(self.tcx, self.id))
            {
                entries.push(format!("{key}: std.mem.replace(mut {place}.{key}, [])"));
                continue;
            }
            // The shared field already contains the snapshot that a direct
            // constructor would produce. Copy that value without dispatching
            // the Rust Clone implementation of the referent.
            let shared_snapshot = types.snapshot_ref(inner) && types.is_copy(inner.peel_refs());
            if !shared_snapshot
                && (!types.is_copy(inner) || types.borrowed(inner) || !self.plain_copy_data(inner))
            {
                return Err(format!("non-copy struct update field {}", field.name));
            }
            let value = if shared_snapshot || inner.is_primitive() {
                format!("{place}.{key}")
            } else {
                format!("({place}.{key}).clone()")
            };
            entries.push(format!("{key}: {value}"));
        }
        let name = self.constructor_ty(ty)?;
        Ok(format!("{name} {{ {} }}", entries.join(", ")))
    }

    // These places have no evaluation effects, even if every field is
    // overridden. Calls, indexing and user-defined Deref need a single read.
    fn update_place(&self, expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Field(base, _) => {
                self.check.expr_ty(base).peel_refs()
                    == self.check.expr_ty_adjusted(base).peel_refs()
                    && self.update_place(base)
            }
            E::Unary(UnOp::Deref, inner) => {
                self.check.expr_ty(inner).is_ref() && self.update_place(inner)
            }
            _ => false,
        }
    }

    fn place_root(&self, expr: &Expr<'_>) -> Option<hir::HirId> {
        match expr.kind {
            E::Path(ref path) => match self.check.qpath_res(path, expr.hir_id) {
                Res::Local(id) => Some(self.aliases.get(&id).copied().unwrap_or(id)),
                _ => None,
            },
            E::DropTemps(x)
            | E::Use(x, _)
            | E::AddrOf(_, _, x)
            | E::Unary(UnOp::Deref, x)
            | E::Field(x, _)
            | E::Index(x, ..) => self.place_root(x),
            _ => None,
        }
    }

    // Blood reads an aggregate argument when the call starts, after every
    // argument has run. Rust copies it before the next argument can change it.
    fn overwritten_argument(&self, args: &[&'tcx Expr<'tcx>]) -> bool {
        args.iter().enumerate().any(|(index, arg)| {
            let ty = self.check.expr_ty_adjusted(arg);
            if ty.is_ref() || ty.is_primitive() {
                return false;
            }
            let Some(root) = self.place_root(arg) else {
                return false;
            };
            args[index + 1..].iter().any(|later| {
                let mut scan = WriteScan {
                    lower: self,
                    root,
                    found: false,
                };
                intravisit::Visitor::visit_expr(&mut scan, later);
                scan.found
            })
        })
    }

    // A builtin Box autoderef makes the expression denote the boxed value.
    // Copying is exact for the immutable, destructor-free shapes admitted by
    // boxed_value; mutable uses are rejected separately.
    fn box_copy_adjustment(&self, expr: &Expr<'tcx>) -> bool {
        let raw = self.check.expr_ty(expr);
        let boxed = raw.peel_refs();
        let Some(inner) = self.program.types.boxed_value(boxed) else {
            return false;
        };
        self.check.expr_adjustments(expr).iter().any(|adjustment| {
            matches!(adjustment.kind, Adjust::Deref(_)) && {
                let target = self.check.instantiate(adjustment.target);
                target == inner
            }
        })
    }

    // Whether writing this place would write through a Box. Blood std.Box has
    // no mutable field projection, so these places need an explicit writeback
    // and are rejected until one is emitted.
    fn box_write_place(&self, place: &Expr<'tcx>) -> bool {
        if self.box_copy_adjustment(place) {
            return true;
        }
        match place.kind {
            E::Field(base, _) | E::Index(base, _, _) => self.box_write_place(base),
            E::Unary(UnOp::Deref, inner) => {
                self.program
                    .types
                    .boxed_value(self.check.expr_ty(inner).peel_refs())
                    .is_some()
                    || self.box_write_place(inner)
            }
            E::AddrOf(_, _, inner) | E::DropTemps(inner) | E::Use(inner, _) => {
                self.box_write_place(inner)
            }
            E::MethodCall(_, receiver, ..) => self.box_write_place(receiver),
            _ => false,
        }
    }

    fn fixed_array_view_use_exact(&self, e: &'tcx Expr<'tcx>) -> bool {
        let mut current = e.hir_id;
        loop {
            let hir::Node::Expr(parent) = self.tcx.parent_hir_node(current) else {
                return false;
            };
            match parent.kind {
                E::Use(inner, _) | E::DropTemps(inner) if inner.hir_id == current => {
                    current = parent.hir_id;
                }
                E::Index(base, ..) if base.hir_id == current => return true,
                E::MethodCall(_, receiver, ..) if receiver.hir_id == current => {
                    let Some(method) = self.check.type_dependent_def_id(parent.hir_id) else {
                        return false;
                    };
                    return self.inherent_slice_method(method, &["iter", "iter_mut", "len", "is_empty"]);
                }
                _ => return false,
            }
        }
    }

    // A conversion to `&mut [T; N]` is represented as an exact-length mutable
    // slice view. That representation preserves indexing and slice iteration,
    // but cannot be passed where Rust still expects the fixed array reference
    // type. Scan the whole body, including closure bodies, and reject every
    // other use instead of emitting ill-typed Blood.
    fn fixed_array_view_uses_exact(&self, block: &'tcx hir::Block<'tcx>, key: hir::HirId) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            exact: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if !self.exact {
                    return;
                }
                if let E::Closure(closure) = e.kind {
                    self.visit_expr(self.lower.tcx.hir_body(closure.body).value);
                    return;
                }
                if self.lower.expr_local(e) == Some(self.key) {
                    self.exact = self.lower.fixed_array_view_use_exact(e);
                    return;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan { lower: self, key, exact: true };
        intravisit::Visitor::visit_block(&mut scan, block);
        scan.exact
    }

    // Inline a local fallible constructor whose loaned input is first stored
    // in the successful result. This is the only ownership representation that
    // preserves failure order: if construction fails before that final store,
    // the caller's object was never moved. Constructors that use or move the
    // loan earlier are rejected instead of approximating drop or error paths.
    fn inline_loan_constructor(&mut self, value: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let E::Call(fun, args) = value.kind else { return Ok(None) };
        let ty::FnDef(target, target_args) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        if !target.is_local() || self.tcx.trait_of_assoc(target).is_some() {
            return Ok(None);
        }
        let target_args = target_args.skip_binder();
        let Some((owner_ty, error)) = result_parts(self.tcx, self.check.expr_ty(value)) else {
            return Ok(None);
        };
        let ty::Adt(owner_def, _) = owner_ty.kind() else { return Ok(None) };
        if !owner_def.did().is_local() || !owner_def.is_struct() {
            return Ok(None);
        }
        let ret = normalized_signature(self.tcx, self.key)?.output();
        let Some((_, ret_error)) = result_parts(self.tcx, ret) else { return Ok(None) };
        if self.tcx.erase_and_anonymize_regions(ret_error)
            != self.tcx.erase_and_anonymize_regions(error)
        {
            return Ok(None);
        }
        let key = Key::original(target);
        if !self.program.functions.contains_key(&key) {
            return Ok(None);
        }
        let body = self.tcx.hir_body_owned_by(target.expect_local());
        if body.params.len() != args.len() {
            return Ok(None);
        }
        let mut loan_position = None;
        for (index, arg) in args.iter().enumerate() {
            let adjusted = self.check.expr_ty_adjusted(arg);
            if !matches!(adjusted.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                continue;
            }
            let root = self.origin(arg).or_else(|| {
                let root_local = self.place_root(arg)?;
                self.tcx
                    .hir_body_owned_by(self.id.expect_local())
                    .params
                    .iter()
                    .position(|param| matches!(param.pat.kind, PatKind::Binding(_, key, _, None) if key == root_local))
            });
            if root.is_none() {
                continue;
            }
            if loan_position.replace(index).is_some() {
                return Ok(None);
            }
        }
        let Some(loan_position) = loan_position else { return Ok(None) };
        let PatKind::Binding(hir::BindingMode::NONE, loan_binding, _, None) =
            body.params[loan_position].pat.kind
        else {
            return Ok(None);
        };
        let E::Block(body_block, None) = body.value.kind else { return Ok(None) };
        let Some(tail) = body_block.expr else { return Ok(None) };
        let target_check = self.tcx.typeck_body(body.id());
        let E::Call(ok_fun, [success]) = tail.kind else { return Ok(None) };
        let E::Path(ref ok_path) = ok_fun.kind else { return Ok(None) };
        if !matches!(
            target_check.qpath_res(ok_path, ok_fun.hir_id),
            Res::Def(hir::def::DefKind::Ctor(..), _)
        ) || result_parts(self.tcx, target_check.expr_ty(tail)).is_none()
        {
            return Ok(None);
        }
        let success_ty = ty::EarlyBinder::bind(self.tcx, target_check.expr_ty(success))
            .instantiate(self.tcx, target_args)
            .skip_normalization();
        if self.tcx.erase_and_anonymize_regions(success_ty)
            != self.tcx.erase_and_anonymize_regions(owner_ty)
        {
            return Ok(None);
        }
        struct LoanUses<'a, 'tcx> {
            check: &'a TypeckResults<'tcx>,
            binding: hir::HirId,
            count: usize,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for LoanUses<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if let E::Path(ref path) = expr.kind
                    && self.check.qpath_res(path, expr.hir_id) == Res::Local(self.binding)
                {
                    self.count += 1;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut prefix = LoanUses { check: target_check, binding: loan_binding, count: 0 };
        for stmt in body_block.stmts {
            intravisit::Visitor::visit_stmt(&mut prefix, stmt);
        }
        if prefix.count != 0 {
            return Ok(None);
        }
        let mut stored = LoanUses { check: target_check, binding: loan_binding, count: 0 };
        intravisit::Visitor::visit_expr(&mut stored, success);
        if stored.count != 1 {
            return Ok(None);
        }

        let mut nested = Lower::new(self.program, key);
        nested.check.args = Some(target_args);
        nested.inline_depth = self.inline_depth + 1;
        nested.inline_root = self.inline_root;
        nested.in_closure = true;
        let mut setup = Vec::new();
        for (index, (expr, param)) in args.iter().zip(body.params).enumerate() {
            let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.pat.kind else {
                return Ok(None);
            };
            if index == loan_position {
                let root = self.origin(expr).or_else(|| {
                    let root_local = self.place_root(expr)?;
                    self.tcx
                        .hir_body_owned_by(self.id.expect_local())
                        .params
                        .iter()
                        .position(|param| matches!(param.pat.kind, PatKind::Binding(_, key, _, None) if key == root_local))
                }).ok_or("inline loan owner")?;
                nested.bindings.insert(
                    binding,
                    self.program.functions[&self.key].params[root].0.clone(),
                );
                continue;
            }
            let actual = self.check.expr_ty_adjusted(expr);
            if !self.check.expr_adjustments(expr).is_empty()
                || (!actual.is_integral() && !actual.is_bool() && !actual.is_char())
            {
                return Ok(None);
            }
            let name = self.unique_local(format!("baLoanCtor{}Arg{index}", self.inline_depth));
            setup.push(format!("let {name}: {} = {}", self.ty(actual)?, self.expr(expr)?));
            nested.bindings.insert(binding, name);
        }
        let mut lines = setup;
        lines.extend(nested.statement_lines(body_block)?);
        lines.push(nested.expr(success)?);
        if nested.blocked.is_some()
            || nested.request.is_some()
            || !nested.prologues.is_empty()
            || !nested.operations.is_empty()
            || !nested.method_witnesses.is_empty()
            || !nested.effects.mutable.is_empty()
        {
            return Ok(None);
        }
        for call in &mut nested.calls {
            call.origins.fill(None);
        }
        self.calls.extend(nested.calls);
        self.concrete_witnesses.extend(nested.concrete_witnesses);
        self.effects.needs.extend(nested.effects.needs);
        self.effects.fails.extend(nested.effects.fails);
        self.inlined_loan_constructors.insert(value.hir_id);
        Ok(Some(block(&lines)))
    }

    // A mutable trait object is represented by its concrete implementor for
    // the duration of the call. When Rust stores the corresponding mutable
    // reference inside a local owner, move that implementor into the owner and
    // restore the caller's mutable place on every structured exit. The deferred
    // restore is registered before any destructor defer for the owner, so drop
    // still observes the writer and the owner itself cannot outlive the loan.
    // The owner containing the temporary object must remain a local mutable
    // place until the deferred restoration. Consuming it, extracting the
    // object early, capturing it, or replacing it would make the restoration
    // either impossible or ordered differently from Rust.
    fn stored_owner_use_valid(
        &self,
        block: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
    ) -> Option<Vec<DefId>> {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            valid: bool,
            methods: Vec<DefId>,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if !self.valid {
                    return;
                }
                if let E::Closure(closure) = expr.kind
                    && self
                        .lower
                        .tcx
                        .closure_captures(closure.def_id)
                        .iter()
                        .any(|capture| capture.get_root_variable() == self.key)
                {
                    self.valid = false;
                    return;
                }
                if let E::Path(ref path) = expr.kind
                    && self.lower.check.qpath_res(path, expr.hir_id) == Res::Local(self.key)
                {
                    let mut use_expr = expr;
                    let mut borrowed = false;
                    loop {
                        let hir::Node::Expr(parent) = self.lower.tcx.parent_hir_node(use_expr.hir_id)
                        else {
                            self.valid = false;
                            return;
                        };
                        match parent.kind {
                            E::Use(inner, _) | E::DropTemps(inner) if inner.hir_id == use_expr.hir_id => {
                                use_expr = parent;
                            }
                            E::AddrOf(_, hir::Mutability::Mut, inner)
                                if inner.hir_id == use_expr.hir_id && !borrowed =>
                            {
                                borrowed = true;
                                use_expr = parent;
                            }
                            E::MethodCall(_, receiver, ..) if receiver.hir_id == use_expr.hir_id => {
                                let Some(method) = self.lower.check.type_dependent_def_id(parent.hir_id)
                                else {
                                    self.valid = false;
                                    return;
                                };
                                let sig = self.lower.tcx.fn_sig(method).skip_binder().skip_binder();
                                let Some(receiver_ty) = sig.inputs().first() else {
                                    self.valid = false;
                                    return;
                                };
                                if !matches!(receiver_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                                    self.valid = false;
                                    return;
                                }
                                self.methods.push(method);
                                return;
                            }
                            _ => {
                                self.valid = false;
                                return;
                            }
                        }
                    }
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan { lower: self, key, valid: true, methods: Vec::new() };
        intravisit::Visitor::visit_block(&mut scan, block);
        scan.valid.then_some(scan.methods)
    }

    fn write_trait_method(&self, method: DefId) -> bool {
        let write = |tr: DefId| self.tcx.def_path_str(tr).as_str() == "std::io::Write";
        if self.tcx.trait_of_assoc(method).is_some_and(write) {
            return true;
        }
        let Some(impl_id) = self.tcx.impl_of_assoc(method) else {
            return false;
        };
        write(
            self.tcx
                .impl_trait_ref(impl_id)
                .instantiate_identity()
                .skip_normalization()
                .def_id,
        )
    }

    fn owner_method_place_root(
        check: &TypeckResults<'tcx>,
        expr: &Expr<'tcx>,
    ) -> Option<hir::HirId> {
        match expr.kind {
            E::Path(ref path) => match check.qpath_res(path, expr.hir_id) {
                Res::Local(id) => Some(id),
                _ => None,
            },
            E::DropTemps(x)
            | E::Use(x, _)
            | E::AddrOf(_, _, x)
            | E::Unary(UnOp::Deref, x)
            | E::Field(x, _)
            | E::Index(x, ..) => Self::owner_method_place_root(check, x),
            _ => None,
        }
    }

    fn assignment_risks_loan(
        &self,
        check: &TypeckResults<'tcx>,
        mut place: &Expr<'tcx>,
        self_key: hir::HirId,
        loan_field: rustc_span::Symbol,
    ) -> bool {
        while let E::Use(inner, _) | E::DropTemps(inner) = place.kind {
            place = inner;
        }
        match place.kind {
            E::Path(ref path) => {
                check.qpath_res(path, place.hir_id) == Res::Local(self_key)
            }
            E::Unary(UnOp::Deref, inner) => {
                Self::owner_method_place_root(check, inner) == Some(self_key)
            }
            E::Field(inner, ident) => {
                ident.name == loan_field
                    && Self::owner_method_place_root(check, inner) == Some(self_key)
            }
            _ => false,
        }
    }

    // A mutable reference stored in an owner is representationally exact only
    // while it still denotes the caller's object. Methods may use it as a
    // std::io::Write receiver (the pinned forwarding implementation does not
    // rebind the reference slot), but assignment, replacement or capture of
    // that slot invalidates the restoration proof. Scan the statically
    // resolved owner methods transitively; any nonlocal or unproved use is
    // rejected rather than approximated.
    fn whole_owner_place(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>, self_key: hir::HirId) -> bool {
        match expr.kind {
            E::Use(inner, _) | E::DropTemps(inner) => Self::whole_owner_place(check, inner, self_key),
            E::AddrOf(_, _, inner) => Self::whole_owner_place(check, inner, self_key),
            E::Unary(hir::UnOp::Deref, inner) => Self::whole_owner_place(check, inner, self_key),
            E::Path(ref path) => check.qpath_res(path, expr.hir_id) == Res::Local(self_key),
            _ => false,
        }
    }

    fn owner_methods_keep_loan(
        &self,
        methods: Vec<DefId>,
        owner_def: DefId,
        loan_field: rustc_span::Symbol,
    ) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            check: &'a TypeckResults<'tcx>,
            self_key: hir::HirId,
            loan_field: rustc_span::Symbol,
            valid: bool,
            methods: Vec<DefId>,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if !self.valid {
                    return;
                }
                if let E::Closure(closure) = expr.kind
                    && self
                        .lower
                        .tcx
                        .closure_captures(closure.def_id)
                        .iter()
                        .any(|capture| capture.get_root_variable() == self.self_key)
                {
                    self.valid = false;
                    return;
                }
                let self_argument = match expr.kind {
                    E::Call(_, args) => args
                        .iter()
                        .any(|arg| Lower::whole_owner_place(self.check, arg, self.self_key)),
                    E::MethodCall(_, _, args, _) => args
                        .iter()
                        .any(|arg| Lower::whole_owner_place(self.check, arg, self.self_key)),
                    _ => false,
                };
                if self_argument {
                    self.valid = false;
                    return;
                }
                match expr.kind {
                    E::Assign(place, _, _) | E::AssignOp(_, place, _)
                        if self.lower.assignment_risks_loan(self.check, place, self.self_key, self.loan_field) =>
                    {
                        self.valid = false;
                        return;
                    }
                    E::Field(base, ident)
                        if ident.name == self.loan_field
                            && Lower::owner_method_place_root(self.check, base) == Some(self.self_key) =>
                    {
                        let mut use_expr = expr;
                        let mut borrowed = false;
                        loop {
                            let hir::Node::Expr(parent) = self.lower.tcx.parent_hir_node(use_expr.hir_id)
                            else {
                                self.valid = false;
                                return;
                            };
                            match parent.kind {
                                E::Use(inner, _) | E::DropTemps(inner) if inner.hir_id == use_expr.hir_id => {
                                    use_expr = parent;
                                }
                                E::AddrOf(_, hir::Mutability::Mut, inner)
                                    if inner.hir_id == use_expr.hir_id && !borrowed =>
                                {
                                    borrowed = true;
                                    use_expr = parent;
                                }
                                E::MethodCall(_, receiver, ..) if receiver.hir_id == use_expr.hir_id => {
                                    let Some(method) = self.check.type_dependent_def_id(parent.hir_id)
                                    else {
                                        self.valid = false;
                                        return;
                                    };
                                    if !self.lower.write_trait_method(method) {
                                        self.valid = false;
                                    }
                                    return;
                                }
                                _ => {
                                    self.valid = false;
                                    return;
                                }
                            }
                        }
                    }
                    E::MethodCall(_, receiver, ..)
                        if Lower::owner_method_place_root(self.check, receiver) == Some(self.self_key)
                            && !matches!(receiver.kind, E::Field(..)) =>
                    {
                        if let Some(method) = self.check.type_dependent_def_id(expr.hir_id) {
                            self.methods.push(method);
                        } else {
                            self.valid = false;
                            return;
                        }
                    }
                    _ => {}
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut pending = methods;
        if let Some(drop_trait) = self.tcx.lang_items().drop_trait() {
            pending.extend(
                self.tcx
                    .all_local_trait_impls(())
                    .get(&drop_trait)
                    .into_iter()
                    .flatten()
                    .filter(|&&imp| {
                        self.tcx
                            .type_of(imp)
                            .instantiate_identity()
                            .skip_normalization()
                            .ty_adt_def()
                            .is_some_and(|def| def.did() == owner_def)
                    })
                    .flat_map(|&imp| {
                        self.tcx
                            .associated_items(imp)
                            .in_definition_order()
                            .filter(|item| item.is_method())
                            .map(|item| item.def_id)
                            .collect::<Vec<_>>()
                    }),
            );
        }
        let mut seen = std::collections::HashSet::new();
        while let Some(method) = pending.pop() {
            if !seen.insert(method) {
                continue;
            }
            let Some(local) = method.as_local() else {
                let Some(write_trait) = self.tcx.trait_of_assoc(method) else {
                    return false;
                };
                if self.tcx.def_path_str(write_trait).as_str() != "std::io::Write" {
                    return false;
                }
                // A pinned Write default only forwards to other Write methods;
                // it never assigns the owner or its loan field. Every override
                // for this local owner type is in this crate, so validate those
                // implementation bodies instead of the nonlocal default body.
                let overrides = self
                    .tcx
                    .all_local_trait_impls(())
                    .get(&write_trait)
                    .into_iter()
                    .flatten()
                    .filter(|&&imp| {
                        self.tcx
                            .type_of(imp)
                            .instantiate_identity()
                            .skip_normalization()
                            .ty_adt_def()
                            .is_some_and(|def| def.did() == owner_def)
                    })
                    .flat_map(|&imp| {
                        self.tcx
                            .associated_items(imp)
                            .in_definition_order()
                            .filter(|item| item.is_method())
                            .map(|item| item.def_id)
                            .collect::<Vec<_>>()
                    });
                pending.extend(overrides);
                continue;
            };
            let body = self.tcx.hir_body_owned_by(local);
            let Some(param) = body.params.first() else {
                return false;
            };
            let PatKind::Binding(_, self_key, _, None) = param.pat.kind else {
                return false;
            };
            let check = self.tcx.typeck(local);
            let mut scan = Scan {
                lower: self,
                check,
                self_key,
                loan_field,
                valid: true,
                methods: Vec::new(),
            };
            intravisit::Visitor::visit_expr(&mut scan, body.value);
            if !scan.valid {
                return false;
            }
            pending.extend(scan.methods);
        }
        true
    }

    fn object_owner_restore(
        &mut self,
        local: &'tcx hir::LetStmt<'tcx>,
        owner_ty: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(init) = local.init else { return Ok(None) };
        let PatKind::Binding(_, key, _, None) = local.pat.kind else { return Ok(None) };
        let ty::Adt(def, owner_args) = owner_ty.kind() else { return Ok(None) };
        if !def.did().is_local() || !def.is_struct() {
            return Ok(None);
        }
        let mut construction = init;
        loop {
            match construction.kind {
                E::Match(head, _, hir::MatchSource::TryDesugar(_)) => {
                    construction = head;
                    // The desugaring wraps the fallible value in Try::branch.
                    if let E::Call(fun, [inner]) = construction.kind
                        && let E::Path(ref path) = fun.kind
                        && let Res::Def(_, branch) = self.check.qpath_res(path, fun.hir_id)
                        && self.tcx.item_name(branch).as_str() == "branch"
                    {
                        construction = inner;
                    }
                }
                E::DropTemps(head) | E::Use(head, _) => construction = head,
                E::Block(block, _) if block.stmts.is_empty() && block.expr.is_some() => {
                    construction = block.expr.unwrap();
                }
                _ => break,
            }
        }
        let (E::Call(_, call_args) | E::MethodCall(_, _, call_args, _)) = construction.kind else {
            return Ok(None);
        };
        let mut found = None;
        for arg in call_args {
            let adjusted = self.check.expr_ty_adjusted(arg);
            let ty::Ref(_, object, hir::Mutability::Mut) = *adjusted.kind() else { continue };
            if let Some(principal) = crate::types::dynamic(object)
                && !self.program.functions[&self.key].object_names.contains_key(&principal)
            {
                continue;
            }
            let root = self.origin(arg).or_else(|| {
                let root_local = self.place_root(arg)?;
                self.tcx
                    .hir_body_owned_by(self.id.expect_local())
                    .params
                    .iter()
                    .position(|param| matches!(param.pat.kind, PatKind::Binding(_, key, _, None) if key == root_local))
            });
            let Some(root) = root else {
                // Concrete views are proved by the ordinary loan analysis.
                if crate::types::dynamic(object).is_none()
                    && !matches!(object.kind(), ty::Param(_))
                {
                    continue;
                }
                return Err("stored mutable object without local owner".into());
            };
            if found.replace((root, adjusted)).is_some() {
                return Err("multiple stored mutable objects".into());
            }
        }
        let Some((root, loan_ty)) = found else { return Ok(None) };
        let erased_loan = self.tcx.erase_and_anonymize_regions(loan_ty);
        let mut fields = Vec::new();
        for field in &def.non_enum_variant().fields {
            let field_ty = self
                .tcx
                .type_of(field.did)
                .instantiate(self.tcx, owner_args)
                .skip_normalization();
            if self.tcx.erase_and_anonymize_regions(field_ty) == erased_loan {
                fields.push(field.name);
            }
        }
        if fields.is_empty() {
            let nested = def.non_enum_variant().fields.iter().any(|field| {
                let field_ty = self
                    .tcx
                    .type_of(field.did)
                    .instantiate(self.tcx, owner_args)
                    .skip_normalization();
                field_ty.walk().any(|arg| {
                    arg.as_type()
                        .is_some_and(|part| self.tcx.erase_and_anonymize_regions(part) == erased_loan)
                })
            });
            if nested {
                return Err("stored mutable object field".into());
            }
            // A function returning a local struct may use a mutable reference
            // without storing it. When the returned type contains the reference
            // type nowhere, even transitively, it cannot own the loan.
            return Ok(None);
        }
        let [field] = fields[..] else {
            return Err("stored mutable object field".into());
        };
        if construction.hir_id != init.hir_id
            && !self.inlined_loan_constructors.contains(&construction.hir_id)
        {
            return Err("stored mutable object constructor failure".into());
        }
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if let E::Block(block, _) = body.value.kind {
            if self.local_reassigned(block, key) {
                return Err("reassigned mutable object owner".into());
            }
            let Some(owner_methods) = self.stored_owner_use_valid(block, key) else {
                return Err("escaped mutable object owner".into());
            };
            if !self.owner_methods_keep_loan(owner_methods, def.did(), field) {
                return Err("mutated stored mutable object".into());
            }
        }
        let owner = self.local_name(key);
        let (writer, writer_ty) = self.program.functions[&self.key].params[root].clone();
        self.storable.insert(writer_ty);
        let field = ident(field);
        Ok(Some(format!(
            "defer {{\n    {writer} = move {owner}.{field}\n}}"
        )))
    }

    // A direct call is expanded in the scope of the original array. Rust
    // keeps that slot exclusively borrowed through the last call. A moved
    // array, an alias, or a closure passed as a callback needs another model.
    fn direct_array_capture(
        &self,
        block: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        capture: &ty::CapturedPlace<'tcx>,
    ) -> bool {
        let root = capture.get_root_variable();
        if !matches!(capture.info.capture_kind, ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable))
            || !capture.place.projections.is_empty()
            || !matches!(self.tcx.parent_hir_node(root), hir::Node::LetStmt(local)
                if local.init.is_some() && matches!(local.pat.kind,
                    PatKind::Binding(hir::BindingMode::MUT, _, _, None)))
        {
            return false;
        }
        let ty::Array(mut item, _) = *capture.place.base_ty.kind() else { return false };
        while let ty::Array(element, _) = *item.kind() {
            item = element;
        }
        if !item.is_primitive() || wide_int(item) {
            return false;
        }
        struct Calls<'tcx> {
            tcx: TyCtxt<'tcx>,
            key: hir::HirId,
            direct: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Calls<'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                match expr.kind {
                    E::Closure(closure) => {
                        self.direct &= !self.tcx.upvars_mentioned(closure.def_id)
                            .is_some_and(|vars| vars.contains_key(&self.key));
                    }
                    E::Path(hir::QPath::Resolved(_, path)) if path.res == Res::Local(self.key) => {
                        self.direct &= matches!(self.tcx.parent_hir_node(expr.hir_id),
                            hir::Node::Expr(parent) if matches!(parent.kind,
                                E::Call(fun, _) if fun.hir_id == expr.hir_id));
                    }
                    _ => intravisit::walk_expr(self, expr),
                }
            }
        }
        let mut calls = Calls { tcx: self.tcx, key, direct: true };
        intravisit::walk_block(&mut calls, block);
        calls.direct
    }

    fn local_reassigned(&self, block: &'tcx hir::Block<'tcx>, key: hir::HirId) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            found: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if self.found {
                    return;
                }
                // walk_expr skips nested bodies. An inlined closure can
                // rebind a captured reference just like the enclosing block.
                if let E::Closure(closure) = e.kind {
                    self.visit_expr(self.lower.tcx.hir_body(closure.body).value);
                    return;
                }
                let target = match e.kind {
                    E::Assign(place, ..) | E::AssignOp(_, place, _) => Some(place),
                    // &mut r makes the reference slot writable, including
                    // *(&mut r) = other. &mut *r only borrows the referent.
                    E::AddrOf(_, hir::Mutability::Mut, place)
                        if self.lower.check.expr_ty(place).is_ref() =>
                    {
                        Some(place)
                    }
                    // A method on &mut T may implicitly borrow the slot
                    // as &mut &mut T, and replace it through its receiver.
                    E::MethodCall(_, receiver, ..)
                        if matches!(
                            self.lower.check.expr_ty_adjusted(receiver).kind(),
                            ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_ref()
                        ) && !self.lower.forwarded_iterator_next(e) =>
                    {
                        Some(receiver)
                    }
                    _ => None,
                };
                if let Some(mut place) = target {
                    while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                        place = inner;
                    }
                    if let E::Path(ref path) = place.kind
                        && self.lower.check.qpath_res(path, place.hir_id) == Res::Local(self.key)
                    {
                        self.found = true;
                        return;
                    }
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            lower: self,
            key,
            found: false,
        };
        intravisit::walk_block(&mut scan, block);
        scan.found
    }

    // Iterator::next on &mut I borrows the reference slot as &mut &mut I.
    // Only the standard forwarding impl guarantees that it never rebinds it.
    fn forwarded_iterator_next(&self, expr: &Expr<'tcx>) -> bool {
        let Some(id) = self.check.type_dependent_def_id(expr.hir_id) else {
            return false;
        };
        if !self.tcx.is_lang_item(id, crate::LangItem::IteratorNext) {
            return false;
        }
        let site = self.check.node_args(expr.hir_id);
        let ty::Ref(_, inner, hir::Mutability::Mut) = site.type_at(0).kind() else {
            return false;
        };
        if inner.has_non_region_param() || !inner.ty_adt_def().is_some_and(|def| def.did().is_local()) {
            return false;
        }
        let (target, args) = self.resolved(id, site);
        target != id && target.krate == id.krate && args.types().eq([*inner])
    }

    fn fixed_local(&self, expr: &Expr<'tcx>) -> bool {
        if let E::Path(ref path) = expr.kind
            && let Res::Local(id) = self.check.qpath_res(path, expr.hir_id)
            && let hir::Node::Pat(pat) = self.tcx.hir_node(id)
            && let PatKind::Binding(mode, ..) = pat.kind
        {
            return mode.1.is_not();
        }
        false
    }

    fn reads_rebindable_ref(&self, init: &Expr<'tcx>) -> bool {
        matches!(self.check.expr_ty(init).kind(), ty::Ref(_, _, hir::Mutability::Not))
            && self.expr_local(init).is_some()
            && !self.fixed_local(init)
    }

    // Allow one fixed reference at the root, then only owned fields.
    // Borrowing through a shared reference does not pin its storage slot:
    // after r = &p.rooms[i], Rust may still allow p.rooms = other.
    // Overloaded deref can run code and yield a different place on each use.
    fn local_field_place(&self, place: &Expr<'tcx>) -> bool {
        match place.kind {
            E::Path(_) => {
                self.place_root(place).is_some()
                    && match self.check.expr_ty(place).kind() {
                        ty::Ref(_, inner, _) => !inner.is_ref() && self.fixed_local(place),
                        _ => true,
                    }
            }
            E::Field(base, _) if !self.check.expr_ty(place).is_ref() => {
                !self.check.expr_adjustments(base).iter().any(|adjustment| {
                    matches!(
                        adjustment.kind,
                        Adjust::Deref(DerefAdjustKind::Overloaded(_))
                    )
                }) && self.local_field_place(base)
            }
            _ => false,
        }
    }

    // An index expression whose value cannot change between the place
    // evaluation and the write. Anything computed is rejected in expression
    // positions that have no way to emit the temporary exactly once.
    fn repeatable_index(&self, expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Lit(_) => true,
            E::Path(_) => self.fixed_local(expr),
            E::DropTemps(inner) | E::Use(inner, _) => self.repeatable_index(inner),
            _ => false,
        }
    }

    // A place that names the same storage each time it is evaluated. Rust
    // checks the indices when the borrow is taken, so test them right there.
    fn stable_place(
        &mut self,
        place: &'tcx Expr<'tcx>,
        checks: &mut Vec<String>,
    ) -> Result<bool, String> {
        match place.kind {
            E::Path(_) => Ok(self.fixed_local(place)
                && !matches!(
                    self.check.expr_ty(place).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                )),
            E::Field(base, _) => self.stable_place(base, checks),
            E::Index(base, index, _)
                if self.builtin_index(base, index)
                    && (matches!(index.kind, E::Lit(_)) || self.fixed_local(index)) =>
            {
                if !self.stable_place(base, checks)? {
                    return Ok(false);
                }
                checks.push(format!(
                    "assert {} < {}.len()",
                    self.expr(index)?,
                    self.expr(base)?
                ));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    // `container.as_mut()` is the identity place only for the standard
    // containers (Vec, arrays, slices): a bounded parameter or a local type
    // can run arbitrary code in its own AsMut impl, which must not be
    // stripped.
    fn as_mut_identity_place(&mut self, expr: &'tcx Expr<'tcx>, inner: &'tcx Expr<'tcx>) -> bool {
        let standard_as_mut =
            self.check
                .type_dependent_def_id(expr.hir_id)
                .is_some_and(|id| {
                    self.tcx.item_name(id).as_str() == "as_mut"
                        && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                            self.tcx.is_diagnostic_item(rustc_span::sym::AsMut, tr)
                        })
                });
        if !standard_as_mut {
            return false;
        }
        // Only Box<T>: AsMut<T> is the identity on a materialized node.
        // A user implementation for another target may run arbitrary code.
        if self.erased_box_local(inner)
            && let ty::Adt(def, args) = self.check.expr_ty(inner).peel_refs().kind()
            && def.is_box()
        {
            return self.check.expr_ty(expr).peel_refs() == args.type_at(0);
        }
        matches!(self.check.expr_ty(expr).peel_refs().kind(), ty::Slice(..))
            && (matches!(
                self.check.expr_ty(inner).peel_refs().kind(),
                ty::Array(..) | ty::Slice(_)
            ) || self
                .check
                .expr_ty(inner)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())))
    }

    // Evaluate the index at the borrow site, even when the write is delayed.
    fn exclusive_index(
        &mut self,
        base: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let Some(base) = self.exclusive_place(base, lines)? else {
            return Ok(None);
        };
        let at = self.unique_local(format!("baAt{}", index.hir_id.local_id.as_u32()));
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        lines.push(format!("assert {at} < {base}.len()"));
        Ok(Some(format!("{base}[{at}]")))
    }

    // The place behind a mutable borrow, with every index evaluated once and
    // checked where Rust takes the borrow.
    fn exclusive_place(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        if let Some(place) = self.loan_receivers.get(&expr.hir_id) {
            return Ok(Some(place.clone()));
        }
        match expr.kind {
            E::Path(_) if self.expr_local(expr).is_some_and(|key| self.prefix_locals.contains_key(&key)) => {
                self.expr(expr).map(Some)
            }
            E::Path(ref path) => {
                let reference = self.check.expr_ty(expr).is_ref();
                let transparent = matches!(
                    self.check.qpath_res(path, expr.hir_id),
                    Res::Local(key) if self.transparent_reference_places.contains(&key)
                );
                if self.place_root(expr).is_none()
                    || reference && !self.fixed_local(expr) && !transparent
                {
                    return Ok(None);
                }
                self.expr(expr).map(Some)
            }
            E::AddrOf(hir::BorrowKind::Ref, _, place) => self.exclusive_place(place, lines),
            E::MethodCall(_, inner, [], _) if self.as_mut_identity_place(expr, inner) => {
                self.exclusive_place(inner, lines)
            }
            // The standard blanket IntoIterator for Iterator returns self.
            // Resolve the implementation as a local IntoIterator may instead
            // have user-defined effects even when the result type is Self.
            E::MethodCall(_, inner, [], _)
                if let Some(id) = self.check.type_dependent_def_id(expr.hir_id)
                    && self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter)
                    && matches!(self.check.expr_ty(inner).kind(), ty::Ref(_, _, hir::Mutability::Mut))
                    && self.check.expr_ty(inner) == self.check.expr_ty(expr)
                    && let (target, args) = self.resolved(id, self.check.node_args(expr.hir_id))
                    && target != id
                    && target.krate == id.krate
                    && args.len() == 1
                    && args[0].as_type() == Some(self.check.expr_ty(inner)) =>
            {
                self.exclusive_place(inner, lines)
            }
            E::Unary(UnOp::Deref, place) if self.check.expr_ty(place).is_ref() => {
                self.exclusive_place(place, lines)
            }
            E::Field(base, _)
                if crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(base).peel_refs()).is_some() =>
            {
                self.exclusive_place(base, lines)
            }
            E::Field(base, field)
                if {
                    let base_ty = self.check.expr_ty(base).peel_refs();
                    base_ty.is_adt() || matches!(base_ty.kind(), ty::Tuple(..))
                } =>
            {
                let base_kind = self.check.expr_ty(base).peel_refs().kind();
                let tuple = matches!(base_kind, ty::Tuple(..));
                let unary = matches!(base_kind, ty::Tuple(fields) if fields.len() == 1);
                let Some(base) = self.exclusive_place(base, lines)? else {
                    return Ok(None);
                };
                let name = field.as_str();
                Ok(Some(if name.starts_with(|c: char| c.is_ascii_digit()) {
                    if unary {
                        format!("{base}.field{name}")
                    } else if tuple {
                        format!("{base}.{name}")
                    } else {
                        format!("{base}.field{name}")
                    }
                } else {
                    format!("{base}.{}", ident(field))
                }))
            }
            E::Index(base, index, _)
                if self.builtin_index(base, index)
                    && self.check.expr_ty(index).peel_refs().is_integral() =>
            {
                if let Some(chunk) = self.mutable_slice_chunk(base) {
                    let at = self.unique_local(format!("baAt{}", index.hir_id.local_id.as_u32()));
                    lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
                    lines.push(format!("assert {at} < {}", chunk.width));
                    return Ok(Some(format!(
                        "{}[{}]",
                        chunk.source,
                        chunk.position(&at)
                    )));
                }
                self.exclusive_index(base, index, lines)
            }
            E::MethodCall(..) if let Some((base, index)) = self.unchecked_slice_method(expr, true)
                && self.check.expr_ty(index) == self.tcx.types.usize =>
            {
                self.exclusive_index(base, index, lines)
            }
            E::MethodCall(_, receiver, [], _)
                if self
                    .check
                    .type_dependent_def_id(expr.hir_id)
                    .is_some_and(|id| self.tcx.item_name(id).as_str() == "as_mut")
                    && matches!(
                        self.check.expr_ty(receiver).peel_refs().kind(),
                        ty::Array(..) | ty::Slice(_)
                    ) =>
            {
                self.exclusive_place(receiver, lines)
            }
            E::MethodCall(..) => self.mutable_slice_place_at(expr, Some(lines)),
            _ => Ok(None),
        }
    }

    // A local binding of slice.get_mut(i)? borrows the element in place.
    // Propagate failure before subsequent writes, and capture the selected
    // index even if i changes.
    fn try_slice_alias(
        &mut self,
        init: &'tcx Expr<'tcx>,
        key: hir::HirId,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind else {
            return Ok(false);
        };
        let E::Call(_, [operand]) = head.kind else {
            return Ok(false);
        };
        let (access, on_missing) = match operand.kind {
            E::MethodCall(_, receiver, [arg], _)
                if let E::Closure(closure) = arg.kind
                    && self
                        .check
                        .type_dependent_def_id(operand.hir_id)
                        .is_some_and(|id| {
                            self.is_option_method(id)
                                && self.tcx.item_name(id).as_str() == "ok_or_else"
                        }) =>
            {
                (receiver, Some((arg, closure.def_id)))
            }
            _ => (operand, None),
        };
        let E::MethodCall(_, base, [index], _) = access.kind else {
            return Ok(false);
        };
        if self.in_closure
            || !self.builtin_index(base, index)
            || !self.local_field_place(base)
            || self.mutable_range_alias(base).is_some()
            || self.mutable_slice_chunk(base).is_some()
            || self.mutable_array_chunk_local(base).is_some()
            || !self
                .check
                .type_dependent_def_id(access.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["get_mut"]))
        {
            return Ok(false);
        }
        let output = normalized_signature(self.tcx, self.key)?.output();
        if self.program.types.borrowed(output) {
            return Ok(false);
        }
        let Some(root) = self.place_root(base) else {
            return Ok(false);
        };
        let Some(owner) = self.exclusive_place(base, lines)? else {
            return Ok(false);
        };
        let at = self.unique_local(format!("baMutAt{}", access.hir_id.local_id.as_u32()));
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        let missing = if let Some((arg, closure)) = on_missing {
            let (_, error) = result_parts(self.tcx, self.check.expr_ty(operand))
                .ok_or("mutable alias error type")?;
            let target = result_parts(self.tcx, output).map(|pair| pair.1);
            if target != Some(error) || !self.program.types.cloneable_data(error) {
                return Err("mutable alias error conversion".into());
            }
            // A by-value capture could drop even on a successful lookup.
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if self.tcx.closure_captures(closure).iter().any(|capture| {
                !capture.is_by_ref()
                    && !self
                        .tcx
                        .type_is_copy_modulo_regions(env, capture.place.base_ty)
            }) {
                return Err("mutable alias error capture".into());
            }
            // Only the closure captures are evaluated eagerly. The body
            // belongs inside the missing-element branch.
            let value = self.closure(arg, &[], lines)?;
            let function = &self.program.functions[&self.key];
            if function.error_value {
                format!("return .Err({value})")
            } else {
                let wrapper = function
                    .error
                    .as_ref()
                    .ok_or("mutable alias error channel")?;
                format!("fail {wrapper} {{ value: {value} }}")
            }
        } else if output
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
        {
            "return .None".into()
        } else {
            return Err("mutable alias return boundary".into());
        };
        lines.push(format!("if {at} >= {owner}.len() {{ {missing} }}"));
        self.aliases.insert(key, root);
        self.bindings.insert(key, format!("{owner}[{at}]"));
        Ok(true)
    }

    // `v[a..b]` as a mutable destination: evaluates the bounds once in the
    // range's written order and asserts the same limits Rust panics on,
    // before any argument of the enclosing call is evaluated. Returns the
    // base place and the start/end temporaries.
    fn subslice_dest(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<(String, String, String)>, String> {
        let mut target = expr;
        while let E::AddrOf(_, _, inner) | E::DropTemps(inner) = target.kind {
            target = inner;
        }
        let E::Index(base, index, _) = target.kind else {
            return Ok(None);
        };
        let direct_range = matches!(index.kind, E::Struct(_, _, hir::StructTailExpr::None))
            || matches!(index.kind, E::Call(fun, [_, _])
                if matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                    if self.tcx.is_lang_item(id, crate::LangItem::RangeInclusiveNew)));
        if !self.partial_range(index) || !direct_range {
            return Ok(None);
        }
        let base_ty = self.check.expr_ty(base).peel_refs();
        if !matches!(base_ty.kind(), ty::Slice(_) | ty::Array(..))
            && !base_ty
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, d.did()))
        {
            return Ok(None);
        }
        if let Some(key) = self.expr_local(base)
            && let Some(alias) = self.mutable_range_aliases.get(&key).cloned()
        {
            // Validate bounds relative to the borrowed window, then flatten
            // both offsets so the resulting place still writes to the owner.
            return Ok(self.checked_edit_range_with_len(index, lines, &alias.length())?
                .map(|(start, end)| (
                    alias.base,
                    format!("({} + {start})", alias.start),
                    format!("({} + {end})", alias.start),
                )));
        }
        let base_place = if let Some(view) = self.mutable_subslice_view(base, lines)? {
            view
        } else if let E::Unary(UnOp::Deref, owner) = base.kind
            && base_ty.is_slice()
            && let E::Path(ref path) = owner.kind
            && let Some(field) = self.deref_vec_field(self.check.expr_ty(owner), true)
        {
            // Keep the write on the original Vec through the explicit DerefMut.
            format!("{}.{field}", self.path(owner, path)?)
        } else if let Some(place) = self.exclusive_place(base, lines)? {
            place
        } else {
            return Ok(None);
        };
        Ok(self
            .checked_edit_range(&base_place, index, lines)?
            .map(|(start, end)| (base_place, start, end)))
    }

    // Keep the write-through borrow when a ranged slice is itself the
    // receiver of another slice operation.
    fn mutable_subslice_view(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let Some((place, start, end)) = self.subslice_dest(expr, lines)? else {
            return Ok(None);
        };
        let view = self.unique_local(format!("baSliceView{}", expr.hir_id.local_id.as_u32()));
        self.program
            .types
            .helpers
            .borrow_mut()
            .insert("baChunkMut".to_owned());
        let limit = self.unique_local(format!("baSliceLimit{}", expr.hir_id.local_id.as_u32()));
        lines.push(format!("let {limit}: u64 = {end}"));
        // Take the cut as a mutable argument. Returning a cut made inside
        // the helper would give the caller a read-only view.
        lines.push(format!("let {view} = baChunkMut(mut {place}[{start}..{limit}])"));
        Ok(Some(view))
    }

    fn checked_edit_range(
        &mut self,
        base_place: &str,
        index: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<(String, String)>, String> {
        self.checked_edit_range_with_len(index, lines, &format!("{base_place}.len()"))
    }

    fn checked_edit_range_with_len(
        &mut self,
        index: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
        len: &str,
    ) -> Result<Option<(String, String)>, String> {
        if self.range_full(index) {
            return Ok(Some(("0u64".into(), len.to_owned())));
        }
        let n = index.hir_id.local_id.as_u32();
        let start = self.unique_local(format!("baDsStart{n}"));
        let end = self.unique_local(format!("baDsEnd{n}"));
        if let E::Call(fun, [start_bound, end_bound]) = index.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self
                .tcx
                .is_lang_item(id, crate::LangItem::RangeInclusiveNew)
        {
            // RangeInclusive::new is unexhausted. slice::index checks the
            // inclusive end before incrementing it, so end == usize::MAX can
            // never reach the increment: end < len implies end < usize::MAX.
            let start_value = self.expr(start_bound)?;
            lines.push(format!("let {start}: u64 = {start_value}"));
            let end_value = self.expr(end_bound)?;
            lines.push(format!("let {end}: u64 = {end_value}"));
            lines.push(format!("assert {end} < {len}"));
            let exclusive_end = self.unique_local(format!("baDsEndExclusive{n}"));
            lines.push(format!("let {exclusive_end}: u64 = {end} + 1"));
            lines.push(format!("assert {start} <= {exclusive_end}"));
            return Ok(Some((start, exclusive_end)));
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = index.kind else {
            return Ok(None);
        };
        let mut have_start = false;
        let mut have_end = false;
        // Rust evaluates the bound expressions in the order they are written.
        // Only the canonical order is accepted; a reversed construction stays
        // a TODO rather than reordering effects.
        let ordered = fields
            .iter()
            .map(|f| f.ident.name.as_str())
            .collect::<Vec<_>>();
        let canonical: &[&str] = match ordered.as_slice() {
            ["start", "end"] => &["start", "end"],
            ["start"] => &["start"],
            ["end"] => &["end"],
            _ => return Ok(None),
        };
        if ordered != canonical {
            return Ok(None);
        }
        use crate::LangItem::{Range, RangeFrom, RangeTo};
        let Some(range_def) = self.check.expr_ty(index).ty_adt_def() else {
            return Ok(None);
        };
        if ![Range, RangeFrom, RangeTo]
            .iter()
            .any(|&item| self.tcx.is_lang_item(range_def.did(), item))
        {
            return Ok(None);
        }
        for field in fields {
            let value = self.expr(field.expr)?;
            match field.ident.name.as_str() {
                "start" => {
                    lines.push(format!("let {start}: u64 = {value}"));
                    have_start = true;
                }
                "end" => {
                    lines.push(format!("let {end}: u64 = {value}"));
                    have_end = true;
                }
                _ => return Ok(None),
            }
        }
        let start_expr = if have_start {
            start.clone()
        } else {
            "0u64".into()
        };
        let end_expr = if have_end {
            end.clone()
        } else {
            len.to_owned()
        };
        if have_start {
            lines.push(format!("assert {start} <= {end_expr}"));
        }
        lines.push(format!("assert {end_expr} <= {len}"));
        Ok(Some((start_expr, end_expr)))
    }

    // Destructuring `as_chunks_mut::<N>()` makes two disjoint symbolic
    // windows over the original slice. Writes stay write-through, so the
    // owner never becomes stale and no writeback is needed.
    fn mutable_as_chunks_binding(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
    ) -> Result<bool, String> {
        // Binding only the chunk half discards the disjoint tail. Keeping the
        // chunk part as a symbolic write-through window is the same aliasing
        // fact proved for the destructured pair.
        if let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind
            && matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
            && let Some((receiver, width, _)) = self.direct_mutable_array_chunks_parts(init)
        {
            let view = self.mutable_chunked_view(receiver, width)?;
            self.mutable_array_views.insert(key, view);
            // The projection is effect-free for the stable owner proved above.
            // Reusing it in the single consuming iteration preserves the exact
            // iterator shape while ordinary len/is_empty uses stay symbolic.
            self.lazy_iterators.insert(key, init);
            return Ok(true);
        }
        let E::MethodCall(_, receiver, [], _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks_mut"
        {
            return Ok(false);
        }
        let PatKind::Tuple([chunks, tail], dots) = pat.kind else {
            return Err("mutable array chunks tuple".into());
        };
        if dots.as_opt_usize().is_some() {
            return Err("mutable array chunks tuple".into());
        }
        let mut keys = Vec::new();
        for part in [chunks, tail] {
            let PatKind::Binding(_, key, _, None) = part.kind else {
                return Err("mutable array chunks tuple binding".into());
            };
            if !matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                return Err("mutable array chunks tuple binding".into());
            }
            keys.push(key);
        }
        let ty::Tuple(fields) = self.check.expr_ty(init).kind() else {
            return Err("mutable array chunks tuple type".into());
        };
        let [chunk_rows, tail_slice] = fields[..] else {
            return Err("mutable array chunks tuple type".into());
        };
        let ty::Ref(_, rows, hir::Mutability::Mut) = chunk_rows.kind() else {
            return Err("mutable array chunks tuple type".into());
        };
        let ty::Slice(row) = rows.kind() else {
            return Err("mutable array chunks tuple type".into());
        };
        let ty::Array(element, len) = row.kind() else {
            return Err("mutable array chunks tuple type".into());
        };
        let Some(width) = crate::types::array_len(self.tcx, *len) else {
            return Err("mutable array chunks width".into());
        };
        if width == 0
            || width > 64
            || !(element.is_numeric() && !wide_int(*element)
                || element.is_bool()
                || element.is_char()
                || self.closed_copy(*element))
        {
            return Err("mutable array chunks payload".into());
        }
        let ty::Ref(_, tail_inner, hir::Mutability::Mut) = tail_slice.kind() else {
            return Err("mutable array chunks tuple type".into());
        };
        if !matches!(tail_inner.kind(), ty::Slice(tail_element) if tail_element == element) {
            return Err("mutable array chunks tuple type".into());
        }
        let view = self.mutable_chunked_view(receiver, width)?;
        self.mutable_array_views.insert(keys[0], view.clone());
        self.mutable_tail_views.insert(keys[1], view);
        Ok(true)
    }

    // A let-else separates a single element from the remaining disjoint
    // slice. Both places still refer to the caller's original storage.
    fn mutable_split_end(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        fallback: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, owner, [], _) = init.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(None);
        };
        if !self.inherent_slice_method(method, &["split_last_mut", "split_first_mut"]) {
            return Ok(None);
        }
        let Some(inner) = self.some_payload(pat) else {
            return Ok(None);
        };
        let PatKind::Tuple([item, rest], dots) = inner.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, item, _, None) = item.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, rest, _, None) = rest.kind else {
            return Ok(None);
        };
        let ty::Slice(element) = *self.check.expr_ty(owner).peel_refs().kind() else {
            return Err("mutable split endpoint receiver".into());
        };
        if dots.as_opt_usize().is_some()
            || !element.is_primitive()
            || !matches!(owner.kind, E::Path(_))
            || self.mutable_range_alias(owner).is_some()
            || self.mutable_slice_chunk(owner).is_some()
        {
            return Err("mutable split endpoint place".into());
        }
        let mut scan = PayloadUses::new(self, item);
        intravisit::Visitor::visit_block(&mut scan, block);
        if scan.violation {
            return Err("mutable split endpoint escape".into());
        }
        let mut setup = Vec::new();
        let base = self
            .exclusive_place(owner, &mut setup)?
            .ok_or("mutable split endpoint owner")?;
        if !setup.is_empty() {
            return Err("computed mutable split endpoint".into());
        }
        let failure = self.statements(fallback)?;
        let len = format!("{base}.len()");
        let (index, start, end) = if self.tcx.item_name(method).as_str() == "split_last_mut" {
            let last = format!("({len} - 1)");
            (last.clone(), "0u64".to_owned(), last)
        } else {
            ("0".to_owned(), "1u64".to_owned(), len.clone())
        };
        self.bindings.insert(item, format!("{base}[{index}]"));
        self.mutable_range_aliases
            .insert(rest, MutableRangeAlias { base, start, end });
        Ok(Some(format!("if {len} == 0 {failure}")))
    }

    // Destructuring split_at_mut creates two disjoint symbolic windows over
    // the original storage. The split itself is a checked division, not a
    // copy: writes through either part must remain writes to the owner.
    fn mutable_split_at_binding(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, receiver, [index], _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        if !self.inherent_slice_method(id, &["split_at_mut"]) {
            return Ok(false);
        }
        if self.check.expr_ty(index) != self.tcx.types.usize {
            return Err("mutable split index".into());
        }
        let PatKind::Tuple([left, right], dots) = pat.kind else {
            return Err("mutable split tuple".into());
        };
        if dots.as_opt_usize().is_some() {
            return Err("mutable split tuple".into());
        }
        let mut keys = Vec::new();
        for part in [left, right] {
            match part.kind {
                PatKind::Wild => keys.push(None),
                PatKind::Binding(hir::BindingMode::NONE, key, _, None)
                    if match self.check.instantiate(self.check.node_type(key)).kind() {
                        ty::Ref(_, inner, hir::Mutability::Mut) => {
                            matches!(inner.kind(), ty::Slice(_))
                        }
                        _ => false,
                    } =>
                {
                    keys.push(Some(key));
                }
                _ => return Err("mutable split tuple binding".into()),
            }
        }
        if keys.iter().all(Option::is_none) {
            return Err("mutable split tuple binding".into());
        }
        if let Some(view) = self.mutable_array_chunk_local(receiver) {
            let n = init.hir_id.local_id.as_u32();
            let mid = self.unique_local(format!("baSplitMid{n}"));
            lines.push(format!("let {mid}: u64 = {}", self.expr(index)?));
            lines.push(format!("assert {mid} <= {}", view.width));
            let chunk_start = view.start();
            let split = format!("(({chunk_start}) + {mid})");
            let chunk_end = format!("(({chunk_start}) + {})", view.width);
            if let Some(key) = keys[0] {
                self.mutable_range_aliases.insert(
                    key,
                    MutableRangeAlias {
                        base: view.source.clone(),
                        start: chunk_start.clone(),
                        end: split.clone(),
                    },
                );
            }
            if let Some(key) = keys[1] {
                self.mutable_range_aliases.insert(
                    key,
                    MutableRangeAlias {
                        base: view.source,
                        start: split,
                        end: chunk_end,
                    },
                );
            }
            return Ok(true);
        }
        // A symbolic window can only be rebuilt from a stable owner place.
        // Computed receivers may have effects or borrow a temporary, so keep
        // them conservative rather than evaluating them again at every use.
        if !matches!(receiver.kind, E::Path(_)) {
            return Err("computed mutable split owner".into());
        }
        let window = if let Some(alias) = self.mutable_range_alias(receiver) {
            alias
        } else if let Some(chunk) = self.mutable_slice_chunk(receiver) {
            chunk.exact_window()
        } else {
            let mut setup = Vec::new();
            let Some(base) = self.exclusive_place(receiver, &mut setup)? else {
                return Err("mutable split owner".into());
            };
            if !setup.is_empty() || self.contains_partial_slice(receiver) {
                return Err("computed mutable split owner".into());
            }
            MutableRangeAlias { end: format!("{base}.len()"), base, start: "0u64".into() }
        };
        let len = window.length();
        let MutableRangeAlias { base, start, end } = window;
        let n = init.hir_id.local_id.as_u32();
        let mid = self.unique_local(format!("baSplitMid{n}"));
        lines.push(format!("let {mid}: u64 = {}", self.expr(index)?));
        lines.push(format!("assert {mid} <= {len}"));
        let split = if start == "0u64" {
            mid.clone()
        } else {
            format!("({start} + {mid})")
        };
        if let Some(key) = keys[0] {
            self.mutable_range_aliases.insert(
                key,
                MutableRangeAlias {
                    base: base.clone(),
                    start: start.clone(),
                    end: split.clone(),
                },
            );
        }
        if let Some(key) = keys[1] {
            self.mutable_range_aliases.insert(
                key,
                MutableRangeAlias {
                    base,
                    start: split,
                    end,
                },
            );
        }
        Ok(true)
    }

    // let (chunks, _) = slice.as_chunks::<N>(). Shared scalars cannot change
    // while the chunks are borrowed, so a grouped copy reads the same values.
    fn byte_chunks(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        // Binding only the chunk half of the returned tuple is the same
        // immutable grouped view; the discarded remainder has no effect.
        if let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind
            && let Some((receiver, size, element, chunk)) = self.direct_array_chunks_parts(init)
        {
            let n = init.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baBytes{n}"));
            let len = self.unique_local(format!("baChunksLen{n}"));
            lines.push(format!(
                "let {source}: [{}] = {}",
                self.ty(element)?,
                self.expr(receiver)?
            ));
            lines.push(format!("let {len}: u64 = {source}.len() / {size}"));
            self.array_chunks.insert(
                key,
                ArrayChunks {
                    source,
                    len,
                    width: size,
                    array_ty: self.ty(chunk)?,
                },
            );
            return Ok(true);
        }
        let E::MethodCall(_, receiver, [], _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks"
        {
            return Ok(false);
        }
        let PatKind::Tuple([chunks, rest], dots) = pat.kind else {
            return Ok(false);
        };
        let chunk_key = match chunks.kind {
            PatKind::Wild => None,
            PatKind::Binding(hir::BindingMode::NONE, key, _, None) => Some(key),
            _ => return Ok(false),
        };
        if dots.as_opt_usize().is_some() {
            return Ok(false);
        }
        let rest_key = match rest.kind {
            PatKind::Wild => None,
            PatKind::Binding(hir::BindingMode::NONE, key, _, None) => Some(key),
            _ => return Ok(false),
        };
        if chunk_key.is_none() && rest_key.is_none() {
            return Ok(false);
        }
        let ty::Slice(chunk) = self.check.pat_ty(chunks).peel_refs().kind() else {
            return Ok(false);
        };
        let ty::Array(element, size) = chunk.kind() else {
            return Ok(false);
        };
        let size = size.try_to_target_usize(self.tcx).unwrap_or(0);
        if size == 0 || size > 64 || scalar_default(*element).is_none() || wide_int(*element) {
            return Ok(false);
        }
        let n = init.hir_id.local_id.as_u32();
        let source = self.unique_local(format!("baBytes{n}"));
        let len = self.unique_local(format!("baChunksLen{n}"));
        lines.push(format!(
            "let {source}: [{}] = {}",
            self.ty(*element)?,
            self.expr(receiver)?
        ));
        lines.push(format!("let {len}: u64 = {source}.len() / {size}"));
        if let Some(rest_key) = rest_key {
            let rest_name = self.local_name(rest_key);
            lines.push(format!(
                "let {rest_name}: [{}] = {source}[{len} * {size}..]",
                self.ty(*element)?
            ));
            self.bindings.insert(rest_key, rest_name);
        }
        if let Some(key) = chunk_key {
            self.array_chunks.insert(
                key,
                ArrayChunks {
                    source,
                    len,
                    width: size,
                    array_ty: self.ty(*chunk)?,
                },
            );
        }
        Ok(true)
    }

    pub(super) fn closed_copy(&self, value: Ty<'tcx>) -> bool {
        if self.program.types.borrowed(value) || wide_int(value) {
            return false;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if self.tcx.type_is_copy_modulo_regions(env, value) {
            return true;
        }
        let ty::Param(param) = value.kind() else {
            return false;
        };
        // Request the existing Copy-bound retry only where lowering needs
        // to copy this parameter. Other methods keep their relaxed signature.
        self.program.functions[&self.key].copies.contains(&param.index)
            && self.program.types.closed_copy_param(self.id, param.index, param.name)
    }

    // `slice.as_chunks::<N>().0` whose N is still a parameter. Its chunks are
    // the same windows as `chunks_exact(N)`; rustc rejects N == 0.
    pub(super) fn symbolic_array_chunks(
        &self,
        expr: &Expr<'tcx>,
        method: &str,
    ) -> Option<(&'tcx Expr<'tcx>, DefId)> {
        if self.key.args.is_some() {
            return None;
        }
        let E::Field(as_chunks, index) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = as_chunks.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(as_chunks.hir_id)?;
        if index.as_str() != "0" || !self.inherent_slice_method(id, &[method]) {
            return None;
        }
        let ty::Slice(chunk) = self.check.expr_ty(expr).peel_refs().kind() else {
            return None;
        };
        let ty::Array(element, width) = chunk.kind() else {
            return None;
        };
        let ty::ConstKind::Param(param) = width.kind() else {
            return None;
        };
        self.program.types.is_copy(*element).then(|| {
            (base, self.tcx.generics_of(self.id).const_param(param, self.tcx).def_id)
        })
    }

    fn direct_array_chunks_parts(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, u64, Ty<'tcx>, Ty<'tcx>)> {
        let E::Field(as_chunks, index) = expr.kind else {
            return None;
        };
        if index.as_str() != "0" {
            return None;
        }
        let E::MethodCall(_, base, [], _) = as_chunks.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(as_chunks.hir_id)?;
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks"
        {
            return None;
        }
        let ty::Slice(chunk) = self.check.expr_ty(expr).peel_refs().kind() else {
            return None;
        };
        let ty::Array(element, size) = chunk.kind() else {
            return None;
        };
        let size = size.try_to_target_usize(self.tcx)?;
        let copy_element = self.closed_copy(*element);
        if size == 0
            || size > 64
            || scalar_default(*element).is_none() && !copy_element
            || wide_int(*element)
        {
            return None;
        }
        Some((base, size, *element, *chunk))
    }

    fn direct_array_chunks_rest_parts(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, u64, Ty<'tcx>)> {
        let E::Field(as_chunks, index) = expr.kind else {
            return None;
        };
        if index.as_str() != "1" {
            return None;
        }
        let E::MethodCall(_, base, [], _) = as_chunks.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(as_chunks.hir_id)?;
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks"
        {
            return None;
        }
        let ty::Slice(element) = self.check.expr_ty(expr).peel_refs().kind() else {
            return None;
        };
        let ty::Tuple(fields) = self.check.expr_ty(as_chunks).peel_refs().kind() else {
            return None;
        };
        let ty::Slice(chunk) = fields[0].peel_refs().kind() else {
            return None;
        };
        let ty::Array(_, size) = chunk.kind() else {
            return None;
        };
        let size = size.try_to_target_usize(self.tcx)?;
        if size == 0 || size > 64 || scalar_default(*element).is_none() || wide_int(*element) {
            return None;
        }
        Some((base, size, *element))
    }

    fn text_view_local(&self, key: hir::HirId) -> bool {
        let name = self
            .bindings
            .get(&key)
            .cloned()
            .unwrap_or_else(|| self.local_name(key));
        self.text_views.contains(&name)
    }

    fn text_view_expr(&self, expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Path(path) => {
                let Res::Local(key) = self.check.qpath_res(&path, expr.hir_id) else {
                    return false;
                };
                self.text_view_local(key)
            }
            E::DropTemps(inner) | E::Use(inner, _) => self.text_view_expr(inner),
            E::Index(base, index, _)
                if self.partial_range(index) && {
                    let ty = self.check.expr_ty(base).peel_refs();
                    ty.is_str()
                        || ty
                            .ty_adt_def()
                            .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
                } =>
            {
                true
            }
            E::Block(block, _) => block.expr.is_some_and(|tail| self.text_view_expr(tail)),
            E::If(_, yes, no) => {
                self.text_view_expr(yes) && no.is_some_and(|no| self.text_view_expr(no))
            }
            E::Match(_, arms, _) => {
                !arms.is_empty() && arms.iter().all(|arm| self.text_view_expr(arm.body))
            }
            _ => false,
        }
    }

    fn contains_text_view(&self, expr: &'tcx Expr<'tcx>) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            found: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if self.lower.text_view_expr(e) {
                    self.found = true;
                    return;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            lower: self,
            found: self.text_view_expr(expr),
        };
        if !scan.found {
            intravisit::walk_expr(&mut scan, expr);
        }
        scan.found
    }

    fn owned_text_expr(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if !self.contains_text_view(expr) {
            return self.expr(expr);
        }
        let old = self.own_text_views;
        self.own_text_views = true;
        let result = self.expr(expr);
        self.own_text_views = old;
        result
    }

    // `base.as_chunks_mut::<N>().0`, optionally followed by iter_mut().
    // The result is the original mutable base place expression, width and
    // scalar element type; the caller still has to prove the place is stable.
    // A projection shares its owner's borrow, but not its extent. Only
    // transparent reborrows can use the entire window's bounds.
    fn window_local(&self, expr: &Expr<'tcx>) -> Option<hir::HirId> {
        let mut place = expr;
        loop {
            match place.kind {
                E::Use(inner, _) | E::DropTemps(inner) | E::AddrOf(hir::BorrowKind::Ref, _, inner) => {
                    place = inner;
                }
                E::Unary(UnOp::Deref, inner) if self.check.expr_ty(inner).is_ref() => place = inner,
                _ => return self.expr_local(place),
            }
        }
    }

    pub(super) fn mutable_slice_chunk(&self, expr: &Expr<'tcx>) -> Option<MutableSliceChunk> {
        let root = self.window_local(expr)?;
        self.mutable_slice_chunks.get(&root).cloned()
    }

    // A row subrange is a new scalar window. Check the row bounds before
    // scaling them, preserving the offset of any enclosing split or cursor.
    fn mutable_array_view(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<MutableChunkedView>, String> {
        if let Some(key) = self.window_local(expr) {
            return Ok(self.mutable_array_views.get(&key).cloned());
        }
        let E::Index(base, range, _) = expr.kind else { return Ok(None) };
        if !self.check.expr_ty(expr).is_slice() {
            return Ok(None);
        }
        let Some(mut view) = self.mutable_array_view(base, lines)? else {
            return Ok(None);
        };
        let (start, end) = self.checked_edit_range_with_len(range, lines, &view.length(false))?
            .ok_or("chunk range bounds")?;
        let width = view.width;
        let offset = view.offset.as_deref().unwrap_or("0u64");
        view.offset = Some(format!("({offset} + {start} * {width})"));
        view.len = format!("(({end} - {start}) * {width})");
        Ok(Some(view))
    }

    pub(super) fn mutable_tail_view(&self, expr: &Expr<'tcx>) -> Option<MutableChunkedView> {
        let root = self.window_local(expr)?;
        self.mutable_tail_views.get(&root).cloned()
    }

    // The entry borrow ends with this compound assignment. An explicit
    // initializer runs even for an occupied key. For or_default we only
    // synthesize a side-effect-free primitive zero.
    fn entry_mutation_place(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, Option<&'tcx Expr<'tcx>>)> {
        let E::Unary(UnOp::Deref, call) = expr.kind else {
            return None;
        };
        let E::MethodCall(or_seg, entry_call, args, _) = call.kind else {
            return None;
        };
        let default = match (or_seg.ident.as_str(), args) {
            ("or_insert", [value]) => Some(value),
            ("or_default", []) => None,
            _ => return None,
        };
        let E::MethodCall(entry_seg, map_receiver, [key], _) = entry_call.kind else {
            return None;
        };
        if entry_seg.ident.as_str() != "entry" {
            return None;
        }
        for hir_id in [call.hir_id, entry_call.hir_id] {
            let Some(id) = self.check.type_dependent_def_id(hir_id) else {
                return None;
            };
            if !matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc")
                || self.tcx.trait_of_assoc(id).is_some()
            {
                return None;
            }
        }
        let map_ty = self.check.expr_ty(map_receiver).peel_refs();
        if !self.program.types.hash_map(map_ty) && !self.program.types.tree_map(map_ty) {
            return None;
        }
        Some((map_receiver, key, default))
    }

    // A discarded `map.entry(key).or_insert(default)` mutable reference has
    // no representation or drop effect. Its only observable behavior is the
    // eager default evaluation followed by insertion of a vacant key.
    fn discarded_entry_insert(&mut self, expr: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let E::MethodCall(or_seg, entry_call, [default], _) = expr.kind else {
            return Ok(None);
        };
        if or_seg.ident.as_str() != "or_insert" {
            return Ok(None);
        }
        let E::MethodCall(entry_seg, map_receiver, [key], _) = entry_call.kind else {
            return Ok(None);
        };
        if entry_seg.ident.as_str() != "entry" {
            return Ok(None);
        }
        for hir_id in [expr.hir_id, entry_call.hir_id] {
            let Some(id) = self.check.type_dependent_def_id(hir_id) else {
                return Ok(None);
            };
            if !matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc")
                || self.tcx.trait_of_assoc(id).is_some()
            {
                return Ok(None);
            }
        }
        let map_ty = self.check.expr_ty(map_receiver).peel_refs();
        if !self.program.types.hash_map(map_ty) {
            return Ok(None);
        }
        let ty::Adt(_, params) = map_ty.kind() else {
            return Err("discarded entry map shape".into());
        };
        let key_ty = params.type_at(0);
        let value_ty = params.type_at(1);
        let abstract_key = matches!(key_ty.kind(), ty::Param(_));
        if abstract_key {
            if self.check.expr_ty(key) != key_ty {
                return Err("discarded entry key".into());
            }
            self.require_hash_bounds(key_ty)?;
        } else if !self.program.types.concrete_hash_map(map_ty) {
            return Err("discarded entry key".into());
        }
        if self.program.types.borrowed(value_ty) || wide_int(value_ty) {
            return Err("discarded entry value".into());
        }
        let n = expr.hir_id.local_id.as_u32();
        let k = self.unique_local(format!("baEntryOnlyKey{n}"));
        let d = self.unique_local(format!("baEntryOnlyDefault{n}"));
        let at = self.unique_local(format!("baEntryOnlyAt{n}"));
        let kt = self.ty(key_ty)?;
        let vt = self.ty(value_ty)?;
        let mut lines = Vec::new();
        let Some(map) = self.exclusive_place(map_receiver, &mut lines)? else {
            return Err("discarded entry receiver".into());
        };
        lines.push(format!("let {k}: {kt} = {}", self.direct_value(key)?));
        lines.push(format!("let {d}: {vt} = {}", self.direct_value(default)?));
        lines.push(format!("let {at}: u64 = {map}.ensure(move {k}, {d})"));
        lines.push("()".into());
        Ok(Some(block(&lines)))
    }

    fn mutable_chunk_tail_rebinding(&self, value: &Expr<'tcx>, key: hir::HirId) -> Option<u64> {
        let mut cursor = value;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::Field(as_chunks, index) = cursor.kind else {
            return None;
        };
        if index.as_str() != "1" {
            return None;
        }
        let E::MethodCall(_, receiver, [], _) = as_chunks.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(as_chunks.hir_id)?;
        if self.tcx.crate_name(method.krate).as_str() != "core"
            || self.tcx.item_name(method).as_str() != "as_chunks_mut"
        {
            return None;
        }
        let E::Path(ref path) = receiver.kind else {
            return None;
        };
        if self.check.qpath_res(path, receiver.hir_id) != Res::Local(key) {
            return None;
        }
        let ty::Tuple(fields) = self.check.expr_ty(as_chunks).kind() else {
            return None;
        };
        let Some(chunks) = fields.first() else {
            return None;
        };
        let ty::Slice(item) = chunks.peel_refs().kind() else {
            return None;
        };
        let ty::Array(_, width) = item.kind() else {
            return None;
        };
        let width = width.try_to_target_usize(self.tcx)?;
        (width > 0).then_some(width)
    }

    fn mutable_chunk_cursor_reassignments(&self, block: &'tcx hir::Block<'tcx>, key: hir::HirId) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            closure_depth: usize,
            found: bool,
            bad: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if self.bad {
                    return;
                }
                if matches!(expr.kind, E::Closure(_)) {
                    self.closure_depth += 1;
                    intravisit::walk_expr(self, expr);
                    self.closure_depth -= 1;
                    return;
                }
                if let E::AddrOf(_, hir::Mutability::Mut, place) = expr.kind
                    && self.lower.check.expr_ty(place).is_ref()
                    && let E::Path(ref path) = place.kind
                    && self.lower.check.qpath_res(path, place.hir_id) == Res::Local(self.key)
                {
                    self.bad = true;
                    return;
                }
                if let E::Assign(place, value, _) = expr.kind {
                    let mut target = place;
                    while let E::DropTemps(inner) | E::Use(inner, _) = target.kind {
                        target = inner;
                    }
                    if let E::Path(ref path) = target.kind
                        && self.lower.check.qpath_res(path, target.hir_id) == Res::Local(self.key)
                    {
                        self.found = true;
                        if self.closure_depth != 0
                            || self.lower.mutable_chunk_tail_rebinding(value, self.key).is_none()
                        {
                            self.bad = true;
                            return;
                        }
                    }
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan {
            lower: self,
            key,
            closure_depth: 0,
            found: false,
            bad: false,
        };
        intravisit::walk_block(&mut scan, block);
        scan.found && !scan.bad
    }

    pub(super) fn mutable_range_alias(&self, expr: &Expr<'tcx>) -> Option<MutableRangeAlias> {
        self.mutable_range_aliases.get(&self.window_local(expr)?).cloned()
    }

    // `slice.chunks_exact_mut(width)` used directly as an iterator. The
    // dynamic width is evaluated once by the caller; every yielded chunk then
    // has exactly that width, so indexing can remain arithmetic on the
    // original write-through storage.
    pub(super) fn direct_mutable_exact_chunks_parts(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, Ty<'tcx>)> {
        let E::MethodCall(_, base, [width], _) = expr.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        if !self.inherent_slice_method(id, &["chunks_exact_mut"]) {
            return None;
        }
        let receiver_ty = self.check.expr_ty(base).peel_refs();
        let element = match receiver_ty.kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                args.type_at(0)
            }
            _ => return None,
        };
        if wide_int(element) || !(element.is_numeric() || element.is_bool() || element.is_char()) {
            return None;
        }
        Some((base, width, element))
    }

    pub(super) fn direct_mutable_array_chunks_parts(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, u64, Ty<'tcx>)> {
        let mut chunks = expr;
        if let E::MethodCall(_, inner, [], _) = expr.kind
            && let Some(iter_id) = self.check.type_dependent_def_id(expr.hir_id)
            && self.tcx.item_name(iter_id).as_str() == "iter_mut"
            && self.tcx.crate_name(iter_id.krate).as_str() == "core"
        {
            chunks = inner;
        }
        let E::Field(as_chunks, index) = chunks.kind else {
            return None;
        };
        if index.as_str() != "0" {
            return None;
        }
        let E::MethodCall(_, base, [], _) = as_chunks.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(as_chunks.hir_id)?;
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks_mut"
        {
            return None;
        }
        let ty::Slice(item) = self.check.expr_ty(chunks).peel_refs().kind() else {
            return None;
        };
        let ty::Array(element, width) = item.kind() else {
            return None;
        };
        let width = width.try_to_target_usize(self.tcx)?;
        let copy_element = self.closed_copy(*element);
        if width == 0
            || width > 64
            || wide_int(*element)
            || !(element.is_numeric() || element.is_bool() || element.is_char() || copy_element)
        {
            return None;
        }
        Some((base, width, *element))
    }

    fn mutable_chunked_view(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        width: u64,
    ) -> Result<MutableChunkedView, String> {
        let (source, len, offset) = self.mutable_array_chunk_owner(receiver)?
            .ok_or("mutable array chunks owner")?;
        Ok(MutableChunkedView { source, width, len, offset })
    }

    // Fixed-array chunks of a mutable slice are flattened into their owner.
    // A contiguous subslice contributes its scalar offset; chunk ordinals stay
    // relative to the beginning of that view, exactly as in Rust.
    fn mutable_array_chunk_owner(
        &mut self,
        base: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String, Option<String>)>, String> {
        // Lazy iterators can be consumed several statements after construction.
        // Only use subslice bounds already evaluated at the binding site.
        if let Some(key) = self.expr_local(base)
            && let Some(alias) = self.mutable_range_aliases.get(&key)
        {
            let len = alias.length();
            return Ok(Some((alias.base.clone(), len, Some(alias.start.clone()))));
        }
        if let Some(row) = self.mutable_slice_chunk(base) {
            let start = row.start();
            return Ok(Some((row.source, row.width, Some(start))));
        }
        let mut place_setup = Vec::new();
        let Some(place) = self.exclusive_place(base, &mut place_setup)? else {
            return Ok(None);
        };
        if !place_setup.is_empty() || self.contains_partial_slice(base) {
            return Err("computed mutable array chunks place".into());
        }
        let len = format!("{place}.len()");
        Ok(Some((place, len, None)))
    }

    fn mutable_array_chunk_local(&self, expr: &Expr<'tcx>) -> Option<MutableArrayChunk> {
        let mut cursor = expr;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::Path(path) = cursor.kind else {
            return None;
        };
        let Res::Local(key) = self.check.qpath_res(&path, cursor.hir_id) else {
            return None;
        };
        self.mutable_array_chunks.get(&key).cloned()
    }

    // A borrowed fixed-size chunk is represented by the scalar element places
    // in the original mutable slice. Only literal indices are place-stable
    // enough to use directly; dynamic chunk indexing remains unsupported.
    fn mutable_array_chunk_place(
        &mut self,
        expr: &Expr<'tcx>,
        index: &Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(view) = self.mutable_array_chunk_local(expr) else {
            return Ok(None);
        };
        let at = match index.kind {
            E::Lit(lit) => match lit.node {
                LitKind::Int(at, _) => at.get(),
                _ => return Err("mutable array chunk index".into()),
            },
            E::Path(ref path) => {
                let Res::Local(key) = self.check.qpath_res(path, index.hir_id) else {
                    return Err("computed mutable array chunk index".into());
                };
                let Some(bound) = self.bindings.get(&key) else {
                    return Err("computed mutable array chunk index".into());
                };
                let Some(digits) = bound.strip_suffix("u64") else {
                    return Err("computed mutable array chunk index".into());
                };
                if digits.is_empty() || !digits.bytes().all(|b| b.is_ascii_digit()) {
                    return Err("computed mutable array chunk index".into());
                }
                digits.parse::<u128>().map_err(|_| "mutable array chunk index".to_string())?
            }
            _ => return Err("computed mutable array chunk index".into()),
        };
        if at >= u128::from(view.width) {
            return Err("mutable array chunk index".into());
        }
        Ok(Some(view.lane(at as u64)))
    }

    fn mutable_array_chunk_value(&self, view: &MutableArrayChunk) -> String {
        let elements = (0..view.width)
            .map(|i| view.lane(i))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{elements}]")
    }

    fn array_chunks_local(&self, expr: &Expr<'tcx>) -> Option<(hir::HirId, ArrayChunks)> {
        let E::Path(path) = expr.kind else {
            return None;
        };
        let Res::Local(key) = self.check.qpath_res(&path, expr.hir_id) else {
            return None;
        };
        let view = self.array_chunks.get(&key)?.clone();
        Some((key, view))
    }

    fn array_chunk_value(&self, view: &ArrayChunks, index: &str) -> String {
        let parts = (0..view.width)
            .map(|i| format!("{}[({index}) * {} + {i}]", view.source, view.width))
            .collect::<Vec<_>>()
            .join(", ");
        format!("[{parts}]")
    }

    // Unsupported uses can still observe only immutable scalar data. Copy at
    // the point of use; optimized len/index/iteration intercepts avoid this.
    pub(super) fn materialize_array_chunks(&mut self, key: hir::HirId, use_id: hir::HirId) -> Code {
        let Some(view) = self.array_chunks.get(&key).cloned() else {
            return Err("array chunks view".into());
        };
        let n = use_id.local_id.as_u32();
        let items = self.unique_local(format!("baChunksItems{n}"));
        let at = self.unique_local(format!("baChunksAt{n}"));
        let mut lines = vec![
            format!("let {items}: Vec<{}> = []", view.array_ty),
            format!("let {at}: u64 = 0"),
        ];
        let value = self.array_chunk_value(&view, &at);
        lines.push(format!(
            "while {at} < {} {}",
            view.len,
            block(&[format!("{items}.push({value})"), format!("{at} += 1")])
        ));
        lines.push(format!("move {items}"));
        Ok(block(&lines))
    }

    // Even fields overwritten by an update run their Default. Emit local
    // implementations as ordinary checked calls, in declaration order.
    fn update_default(&mut self, ty: Ty<'tcx>, method: DefId) -> Code {
        let ty::Adt(def, args) = *ty.kind() else {
            return Err("struct update default".into());
        };
        let mut setup = Vec::new();
        let mut entries = Vec::new();
        for field in def.all_fields() {
            let inner = field.ty(self.tcx, args).skip_normalization();
            let value = if let Some(value) = self.derived_default(inner) {
                value
            } else if self.program.types.hash_map(inner) {
                "Map.new()".into()
            } else if self.program.types.hash_set(inner) {
                "Set.new()".into()
            } else {
                let (target, params) = self.resolved(method, self.tcx.mk_args(&[inner.into()]));
                if !target.is_local() || !params.is_empty() {
                    return Err(format!("unsupported field default {inner}"));
                }
                let call = self.invoke(Key::original(target), &[], None)?;
                let temp = self.unique_local(format!("default_{}_{}", field.name, setup.len()));
                setup.push(format!("let {temp}: {} = {call}", self.ty(inner)?));
                temp
            };
            entries.push(format!("{}: {value}", ident(field.name)));
        }
        let name = self.constructor_ty(ty)?;
        Ok(with_setup(
            setup,
            format!("{name} {{ {} }}", entries.join(", ")),
        ))
    }

    fn derived_struct_default(&self, ty: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let Some(method) = tcx.get_diagnostic_item(sym::default_fn) else {
            return false;
        };
        let Some(default_trait) = tcx.trait_of_assoc(method) else {
            return false;
        };
        let (target, _) = self.resolved(method, tcx.mk_args(&[ty.into()]));
        // The attribute alone is also legal on handwritten impls. Hygiene
        // distinguishes rustc's built-in derive from a same-named macro.
        // Explicit field defaults override the field type's Default.
        tcx.impl_of_assoc(target).is_some_and(|implementation| {
            builtin_derived_impl(tcx, implementation, default_trait, sym::Default)
        }) && !self.program.types.has_key_table(ty)
            && ty
                .ty_adt_def()
                .is_some_and(|def| def.all_fields().all(|f| f.value.is_none()))
    }

    // A handwritten Default whose whole body names one fieldless variant is
    // that constant: no other effect can precede or follow it.
    fn constant_variant_default(&self, ty: Ty<'tcx>) -> Option<DefId> {
        let tcx = self.tcx;
        let method = tcx.get_diagnostic_item(sym::default_fn)?;
        let (target, _) = self.resolved(method, tcx.mk_args(&[ty.into()]));
        let body = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
        let tail = crate::program::direct_tail(body.value)?;
        let E::Path(ref path) = tail.kind else {
            return None;
        };
        match tcx.typeck(target.as_local()?).qpath_res(path, tail.hir_id) {
            Res::Def(hir::def::DefKind::Ctor(hir::def::CtorOf::Variant, hir::def::CtorKind::Const), ctor) => {
                let variant = tcx.parent(ctor);
                (ty.ty_adt_def()?.did() == tcx.parent(variant)).then_some(variant)
            }
            _ => None,
        }
    }

    // A derived Default builds each field from its own Default.
    fn derived_default(&self, ty: Ty<'tcx>) -> Option<String> {
        match ty.kind() {
            ty::Array(inner, len) => {
                let count = crate::types::array_len(self.tcx, *len)?;
                if count == 0 || count > 64 {
                    return None;
                }
                let value = self.derived_default(*inner)?;
                Some(format!("[{}]", vec![value; count as usize].join(", ")))
            }
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.ty(args.type_at(0)).ok()?;
                Some(format!("{}.None", self.ty(ty).ok()?))
            }
            ty::Adt(def, _) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                Some("[]".into())
            }
            ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String) => {
                Some("\"\"".into())
            }
            ty::Adt(..) if self.program.types.hash_map(ty) => {
                self.ty(ty).ok()?;
                Some("Map.new()".into())
            }
            ty::Adt(..) if self.program.types.hash_set(ty) => {
                self.ty(ty).ok()?;
                Some("Set.new()".into())
            }
            ty::Adt(..) if self.program.types.tree_map(ty) || self.program.types.tree_set(ty) => {
                self.ty(ty).ok()?;
                Some("[]".into())
            }
            ty::Adt(def, args) if def.is_struct() && def.did().is_local() => {
                let tcx = self.tcx;
                if !self.derived_struct_default(ty) {
                    return None;
                }
                if let Some(tree) = self.program.types.map_trees.get(&def.did()) {
                    return Some(format!(
                        "{} {{ {}: [Map.new<{}, u64>()], {}: [Option<{}>.None] }}",
                        self.ty(ty).ok()?, ident(tree.edges), self.ty(args.type_at(0)).ok()?,
                        ident(tree.payload), self.ty(args.type_at(1)).ok()?,
                    ));
                }
                let fields = def
                    .all_fields()
                    .map(|field| {
                        let value =
                            self.derived_default(field.ty(tcx, args).skip_normalization())?;
                        let name = field.name.as_str();
                        Some(if name.starts_with(|c: char| c.is_ascii_digit()) {
                            format!("field{name}: {value}")
                        } else {
                            format!("{}: {value}", ident(field.name))
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{} {{ {} }}", self.ty(ty).ok()?, fields.join(", ")))
            }
            ty::Adt(def, _) if def.is_enum() && def.did().is_local() => {
                let tcx = self.tcx;
                if !self.derived_struct_default(ty) {
                    let variant = self.constant_variant_default(ty)?;
                    return Some(format!("{}.{}", self.ty(ty).ok()?, tcx.item_name(variant)));
                }
                let variant = def.variants().iter().find(|variant| {
                    #[allow(deprecated)]
                    tcx.get_attrs(variant.def_id, rustc_span::kw::Default)
                        .next()
                        .is_some()
                })?;
                if !variant.fields.is_empty() {
                    return None;
                }
                Some(format!("{}.{}", self.ty(ty).ok()?, variant.name))
            }
            // A tuple Default is exact: std implements it for tuples whose
            // members all implement Default, field by field, recursively.
            ty::Tuple(fields) if fields.len() == 1 => {
                let part = self.derived_default(fields[0])?;
                Some(format!("(BaTuple1 {{ field0: {part} }})"))
            }
            ty::Tuple(fields) if !fields.is_empty() && fields.len() <= 12 => {
                let parts = fields
                    .iter()
                    .map(|field| self.derived_default(field))
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("({})", parts.join(", ")))
            }
            _ if ty.is_numeric() && !wide_int(ty) || ty.is_bool() || ty.is_char() => {
                scalar_default(ty).map(str::to_string)
            }
            _ => None,
        }
    }

    fn origin(&self, expr: &Expr<'_>) -> Option<usize> {
        self.origins.get(&self.place_root(expr)?).copied()
    }

    pub fn wrap_prologue(&self, code: String) -> String {
        if self.prologues.is_empty() {
            return code;
        }
        let mut lines = self.prologues.clone();
        lines.push(code);
        block(&lines)
    }

    fn local_name(&self, key: hir::HirId) -> String {
        self.local_names.borrow_mut().name(self.program, key)
    }

    fn unique_local(&self, mut name: String) -> String {
        while self.program.global_names.contains(&name)
            || self.local_names.borrow().used.contains(&name)
        {
            name.push('_');
        }
        name
    }

    // Structurally evaluate a condition built only from boolean literals and
    // short-circuit operators. Any operand that Rust would evaluate stays
    // unknown, so folding never discards an effect.
    fn const_bool(&self, e: &Expr<'tcx>) -> Option<bool> {
        match e.kind {
            E::Path(ref path)
                if let Res::Def(hir::def::DefKind::AssocConst, id) =
                    self.check.qpath_res(path, e.hir_id) =>
            {
                self.associated_bool(id, e)
            }
            E::Lit(lit) => match lit.node {
                LitKind::Bool(value) => Some(value),
                _ => None,
            },
            E::Binary(op, x, y) => {
                let left = self.const_bool(x)?;
                match op.node.as_str() {
                    "&&" if !left => Some(false),
                    "||" if left => Some(true),
                    "&&" | "||" => self.const_bool(y),
                    _ => None,
                }
            }
            E::Unary(UnOp::Not, x) => self.const_bool(x).map(|v| !v),
            E::DropTemps(x) | E::Use(x, _) => self.const_bool(x),
            _ => None,
        }
    }

    fn reused_snapshot_match_scrutinee(
        &self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> bool {
        let E::Path(hir::QPath::Resolved(_, path)) = head.kind else {
            return false;
        };
        let Res::Local(key) = path.res else {
            return false;
        };
        let head_ty = self.check.expr_ty_adjusted(head);
        if head_ty.is_ref()
            || self.program.types.is_copy(head_ty)
            || !self.program.types.snapshot_cloneable_data(head_ty)
        {
            return false;
        }
        arms.iter().any(|arm| {
            let mut scan = KeyUseScan {
                check: &self.check,
                key,
                found: false,
            };
            intravisit::Visitor::visit_expr(&mut scan, arm.body);
            if let Some(guard) = arm.guard {
                intravisit::Visitor::visit_expr(&mut scan, guard);
            }
            scan.found
        })
    }

    fn pattern_unused_in_arm(&self, pat: &Pat<'tcx>, arm: &hir::Arm<'tcx>) -> bool {
        let PatKind::Binding(_, key, _, None) = pat.kind else {
            return false;
        };
        let mut scan = KeyUseScan {
            check: &self.check,
            key,
            found: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, arm.body);
        if let Some(guard) = arm.guard {
            intravisit::Visitor::visit_expr(&mut scan, guard);
        }
        !scan.found
    }

    fn assignment_writebacks(&self, place: &'tcx Expr<'tcx>) -> Vec<String> {
        self.writebacks
            .iter()
            .filter(|writeback| {
                let mut scan = KeyUseScan {
                    check: &self.check,
                    key: writeback.key,
                    found: false,
                };
                <KeyUseScan as intravisit::Visitor>::visit_expr(&mut scan, place);
                scan.found
            })
            .map(|writeback| writeback.store.clone())
            .chain(self.payload_stores.get(&place.hir_id).cloned())
            .collect()
    }

    // In Option<usize>::and_then(|i| place.get_mut(i)) the temporary loan
    // need never be stored in an Option. Only inline the identity index, with
    // no closure setup, custom receiver projections or extra statements.
    fn optional_get_mut(
        &self,
        init: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, input, [callback], _) = init.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(init.hir_id)?;
        let ty::Adt(def, args) = self.check.expr_ty(input).kind() else {
            return None;
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            || args.type_at(0) != self.tcx.types.usize
            || !self.is_option_method(method)
            || self.tcx.item_name(method).as_str() != "and_then"
        {
            return None;
        }
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
            return None;
        };
        let E::MethodCall(_, owner, [index], _) = body.value.kind else {
            return None;
        };
        if !matches!(closure.capture_clause, rustc_ast::CaptureBy::Ref)
            || !matches!(index.kind, E::Path(ref path) if self.check.qpath_res(path, index.hir_id) == Res::Local(key))
            || !self.builtin_projection(owner)
        {
            return None;
        }
        Some((input, body.value))
    }

    // Only erase the actual Option::as_mut function item. Closures and
    // user methods may have effects or select a different reference.
    fn flatten_mut_slot(&self, init: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, lookup, [callback], _) = init.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(init.hir_id)?;
        let E::Path(_) = callback.kind else {
            return None;
        };
        let ty::FnDef(project, _) = *self.check.expr_ty(callback).kind() else {
            return None;
        };
        (self.is_option_method(method)
            && self.tcx.item_name(method).as_str() == "and_then"
            && self.is_option_method(project)
            && self.tcx.item_name(project).as_str() == "as_mut")
            .then_some(lookup)
    }

    // A directly proven `slice.iter_mut().find(predicate)` call. The
    // caller still decides how the resulting single mutable borrow is scoped.
    fn mutable_find_parts(
        &self,
        init: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, receiver, [predicate], _) = init.kind else {
            return None;
        };
        if !self.iterator_method(init, "find") || !matches!(predicate.kind, E::Closure(_)) {
            return None;
        }
        let E::MethodCall(_, owner, [], _) = receiver.kind else {
            return None;
        };
        if !self
            .check
            .type_dependent_def_id(receiver.hir_id)
            .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
            || !self.builtin_projection(owner)
        {
            return None;
        }
        Some((owner, predicate))
    }

    // Collect the leaf bindings of a mutable tuple destructuring that match
    // ergonomics has typed as mutable references. This is a pattern-language
    // restriction, not recognition of a particular program shape: arbitrary
    // tuple width/nesting is accepted, while literals, slices and explicit
    // reference patterns remain outside this write-through representation.
    fn mutable_pattern_keys(&self, pat: &'tcx Pat<'tcx>, keys: &mut Vec<hir::HirId>) -> bool {
        match pat.kind {
            PatKind::Binding(hir::BindingMode::NONE, key, _, None) => {
                if !matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return false;
                }
                keys.push(key);
                true
            }
            PatKind::Wild => true,
            PatKind::Tuple(parts, _) => parts
                .iter()
                .all(|part| self.mutable_pattern_keys(part, keys)),
            _ => false,
        }
    }

    fn option_get_mut_writeback(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let chained = self.optional_get_mut(local.init);
        let slot = self.flatten_mut_slot(local.init);
        let mut lookup = chained.map_or(slot.unwrap_or(local.init), |(_, lookup)| lookup);
        let mut deferred_find = false;
        if chained.is_none()
            && slot.is_none()
            && let E::Path(ref path) = lookup.kind
            && let Res::Local(key) = self.check.qpath_res(path, lookup.hir_id)
            && let Some(init) = self.lazy_iterators.get(&key).copied()
            && self.mutable_find_parts(init).is_some()
        {
            self.lazy_iterators.remove(&key);
            deferred_find = true;
            lookup = init;
        }
        let E::MethodCall(_, receiver, call_args, _) = lookup.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(lookup.hir_id) else {
            return Ok(None);
        };
        let method_name = self.tcx.item_name(method);
        enum Lookup<'tcx> {
            First,
            Last,
            Index(&'tcx Expr<'tcx>),
            Map(&'tcx Expr<'tcx>),
            Find(&'tcx Expr<'tcx>),
        }
        let (receiver, access_kind) =
            if self.inherent_slice_method(method, &["get_mut", "first_mut", "last_mut"]) {
                match (method_name.as_str(), call_args) {
                    ("get_mut", [index]) => (receiver, Lookup::Index(index)),
                    ("first_mut", []) => (receiver, Lookup::First),
                    ("last_mut", []) => (receiver, Lookup::Last),
                    _ => return Ok(None),
                }
            } else if lookup.hir_id == local.init.hir_id
                && self.inherent_std_call(lookup, "get_mut")
                && self.program.types.hash_map(self.check.expr_ty(receiver).peel_refs())
                && let [key] = call_args
            {
                (receiver, Lookup::Map(key))
            } else if (lookup.hir_id == local.init.hir_id || deferred_find)
                && self.iterator_method(lookup, "find")
                && let [predicate] = call_args
                && let E::MethodCall(_, owner, [], _) = receiver.kind
                && self
                    .check
                    .type_dependent_def_id(receiver.hir_id)
                    .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
                && self.builtin_projection(owner)
            {
                if !matches!(predicate.kind, E::Closure(_)) {
                    return Err("mutable find predicate".into());
                }
                (owner, Lookup::Find(predicate))
            } else {
                return Ok(None);
            };
        let PatKind::TupleStruct(ref path, [inner], dots) = local.pat.kind else {
            return Ok(None);
        };
        if dots.as_opt_usize().is_some() {
            return Err("get_mut pattern".into());
        }
        let ctor = self
            .check
            .qpath_res(path, local.pat.hir_id)
            .opt_def_id()
            .ok_or("get_mut pattern constructor")?;
        if !self
            .tcx
            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
        {
            return Ok(None);
        }
        let mut keys = Vec::new();
        if !self.mutable_pattern_keys(inner, &mut keys) || keys.is_empty() {
            return Err("get_mut binding".into());
        }
        let find = matches!(access_kind, Lookup::Find(_));
        if chained.is_some() || find {
            for &key in &keys {
                let mut scan = PayloadUses::new(self, key);
                intravisit::Visitor::visit_expr(&mut scan, yes);
                if scan.violation {
                    return Err(if find {
                        "unsafe mutable find alias use".into()
                    } else {
                        "unsafe chained get_mut alias use".into()
                    });
                }
            }
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        let element = match receiver_ty.kind() {
            ty::Array(element, _) | ty::Slice(element) => *element,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                args.type_at(0)
            }
            ty::Adt(_, args) if matches!(access_kind, Lookup::Map(_)) => {
                let key = args.type_at(0);
                if self.check.node_args(lookup.hir_id).types().last() != Some(key)
                    || keys.len() != 1
                    || !args.type_at(1).is_usize() && !key.is_integral()
                {
                    return Err("mutable hash map lookup".into());
                }
                if matches!(key.kind(), ty::Param(_)) {
                    self.require_hash_bounds(key)?;
                } else if !self.program.types.hash_key(key) {
                    return Err("mutable hash map key".into());
                }
                args.type_at(1)
            }
            _ => return Err("get_mut receiver".into()),
        };
        if wide_int(element) || !self.program.types.cloneable_data(element) {
            return Err("get_mut payload".into());
        }
        let mut setup = Vec::new();
        let Some(owner) = self.exclusive_place(receiver, &mut setup)? else {
            return Err("get_mut receiver place".into());
        };
        if !setup.is_empty() {
            return Err("computed get_mut receiver".into());
        }
        let n = local.init.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baGetMutAt{n}"));
        let mut lines = Vec::new();
        let mut owner = owner;
        let access = match access_kind {
            Lookup::Map(key) => {
                let query = self.expr(key)?;
                let values = self.unique_local(format!("baGetMutValues{n}"));
                // Blood cannot call Vec::push through the values view.
                // For a single push of an existing shared reference, the
                // occupied branch can update and replace an owned snapshot.
                if !element.is_usize() {
                    let ty::Adt(def, params) = element.kind() else {
                        return Err("mutable hash map lookup".into());
                    };
                    let call = shared_write::single(yes).ok_or("mutable hash bucket")?;
                    let E::MethodCall(_, bucket, [item], _) = call.kind else {
                        return Err("mutable hash bucket".into());
                    };
                    if !self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                        || !self.program.types.global_allocator(params)
                        || !self.program.types.snapshot_ref(params.type_at(0))
                        || self.expr_local(bucket) != Some(keys[0])
                        || self.expr_local(item).is_none()
                        || self.check.expr_ty(item) != self.check.expr_ty_adjusted(item)
                        || !self.check.type_dependent_def_id(call.hir_id)
                            .is_some_and(|id| self.inherent_vec_method(id, &["push"]))
                    {
                        return Err("mutable hash bucket".into());
                    }
                    let key_ty = self.ty(self.check.expr_ty(key).peel_refs())?;
                    let value_ty = self.ty(element)?;
                    let value = self.value(item)?;
                    let fallback = no.map(|e| self.expr(e)).transpose()?.unwrap_or_else(|| "()".into());
                    let hit = block(&[
                        format!("let {values}: {value_ty} = ({owner}.lookup({at})).unwrap_or([])"),
                        format!("{values}.push({value})"),
                        format!("{owner}.insert({at}, {values})"),
                        "()".into(),
                    ]);
                    return Ok(Some(block(&[
                        format!("let {at}: {key_ty} = {query}"),
                        format!("if {owner}.contains({at}) {hit} else {{ {fallback} }}"),
                    ])));
                }
                lines.push(format!("let {at}: u64 = {owner}.index_of_opt({query}).unwrap_or({owner}.len())"));
                lines.push(format!("let {values} = {owner}.values_view_mut()"));
                owner = values;
                format!("{owner}[{at}]")
            }
            Lookup::First => format!("{owner}[0]"),
            Lookup::Last => format!("{owner}[{owner}.len() - 1]"),
            Lookup::Index(index) => {
                if chained.is_none() {
                    lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
                }
                format!("{owner}[{at}]")
            }
            Lookup::Find(predicate) => {
                // End the search before entering the user block so its
                // break and continue still target the original loop.
                let item = format!("{owner}[{at}]");
                let test = self.closure(predicate, &[&item], &mut lines)?;
                lines.push(format!("let {at}: u64 = 0"));
                let step = block(&[format!("if ({test}) {{ break }}"), format!("{at} += 1")]);
                lines.push(format!("while {at} < {owner}.len() {step}"));
                item
            }
        };
        if slot.is_some() {
            if keys.len() != 1
                || !matches!(inner.kind, PatKind::Binding(..))
                || !matches!(access_kind, Lookup::Index(_))
                || !self.builtin_projection(receiver)
                || !matches!(element.kind(), ty::Adt(def, args)
                    if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    && !args.type_at(0).is_ref())
            {
                return Err("unsupported optional slot".into());
            }
            let guard = format!("{at} < {owner}.len()");
            let branch = self.conditional_payload(keys[0], &access, None, yes, no, Some(&guard))?;
            return Ok(Some(with_setup(lines, branch)));
        }
        let previous: Vec<_> = keys
            .iter()
            .map(|&key| (key, self.bindings.get(&key).cloned()))
            .collect();
        let bound = self.bind_pattern(inner, &access, &mut lines);
        let lowered_yes = bound.and_then(|()| self.expr(yes));
        for (key, old) in previous.into_iter().rev() {
            if let Some(old) = old {
                self.bindings.insert(key, old);
            } else {
                self.bindings.remove(&key);
            }
        }
        let yes = lowered_yes?;
        let no = no
            .map(|e| self.expr(e))
            .transpose()?
            .unwrap_or_else(|| "()".into());
        let no = if no.starts_with('{') {
            no
        } else {
            format!("{{ {no} }}")
        };
        if let Some((input, _)) = chained {
            // Blood cannot call array.len() in a pattern guard. Keep the
            // bounds check in the Some arm, after evaluating the input once.
            let subject = self.unique_local(format!("baIndexOption{n}"));
            lines.push(format!(
                "let {subject}: Option<u64> = {}",
                self.expr(input)?
            ));
            lines.push(format!(
                "match {subject} {{ .Some({at}) => if {at} < {owner}.len() {yes} else {no}, .None => {no} }}"
            ));
            return Ok(Some(block(&lines)));
        }
        let guard = if matches!(access_kind, Lookup::Index(_) | Lookup::Find(_) | Lookup::Map(_)) {
            format!("{at} < {owner}.len()")
        } else {
            format!("{owner}.len() > 0")
        };
        lines.push(format!("if {guard} {yes} else {no}"));
        Ok(Some(block(&lines)))
    }

    // Lower if-let with a single mutable aggregate payload. Local enums
    // have named fields in Blood, while Option uses positional syntax.
    fn conditional_payload(
        &mut self,
        key: hir::HirId,
        owner: &str,
        variant: Option<(&str, &str)>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
        guard: Option<&str>,
    ) -> Code {
        let mut scan = PayloadUses::new(self, key);
        intravisit::Visitor::visit_expr(&mut scan, yes);
        if scan.violation {
            return Err(if variant.is_some() {
                "mutable pattern alias".into()
            } else {
                "unsafe Option::as_mut alias use".into()
            });
        }
        let writes = scan.writes;
        let source = self.unique_local(format!("baSource{}", key.local_id.as_u32()));
        let copy = self.local_name(key);
        let pattern = if let Some((name, variant)) = variant {
            self.register_payload_stores(writes, owner, name, variant, &copy);
            format!(".{variant} {{ field0: {source} }}")
        } else {
            self.register_option_stores(writes, owner, &copy);
            format!(".Some({source})")
        };
        self.bindings.insert(key, copy.clone());
        let yes = self.expr(yes)?;
        let arm = block(&[format!("let {copy} = ({source}).clone()"), yes]);
        let fallback = no
            .map(|e| self.expr(e))
            .transpose()?
            .unwrap_or_else(|| "()".into());
        let branch = format!("match {owner} {{ {pattern} => {arm}, _ => {fallback} }}");
        Ok(if let Some(guard) = guard {
            format!("if {guard} {{ {branch} }} else {{ {fallback} }}")
        } else {
            branch
        })
    }

    // An Iterator poll returns an Item independent of the temporary borrow
    // of the cursor. Move the cursor out only for that call, then restore it
    // before matching the result, including on the early-return path.
    fn conditional_cursor_poll(
        &mut self,
        local: &'tcx hir::LetExpr<'tcx>,
        key: hir::HirId,
        payload: Ty<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, owner) = local.init.kind
            else { return Ok(None) };
        let E::Block(body, _) = yes.kind else { return Ok(None) };
        let first = match body.stmts.first().map(|stmt| stmt.kind) {
            Some(hir::StmtKind::Expr(expr) | hir::StmtKind::Semi(expr)) => expr,
            None if let Some(expr) = body.expr => expr,
            _ => return Ok(None),
        };
        let E::If(cond, _, _) = first.kind else { return Ok(None) };
        let E::Let(test) = cond.kind else { return Ok(None) };
        let poll = test.init;
        let E::MethodCall(_, cursor, [], _) = poll.kind else { return Ok(None) };
        let Some(method) = self.check.type_dependent_def_id(poll.hir_id)
            else { return Ok(None) };
        let reverse = self.tcx.trait_of_assoc(method).filter(|&tr| {
            Some(tr) == self.double_ended_trait()
                && self.tcx.item_name(method).as_str() == "next_back"
        });
        if (reverse.is_none() && !self.tcx.is_lang_item(method, crate::LangItem::IteratorNext))
            || !self.local_field_place(owner)
            || self.expr_local(cursor) != Some(key)
            || self.check.node_args(poll.hir_id).type_at(0) != payload
            || !crate::program::only_borrow_uses(
                self.tcx.hir_body_owned_by(self.id.expect_local()),
                key,
                &HashSet::from([cursor.hir_id]),
            )
        {
            return Ok(None);
        }
        let mut setup = Vec::new();
        let Some(place) = self.exclusive_place(owner, &mut setup)? else { return Ok(None) };
        if !setup.is_empty() {
            return Ok(None);
        }
        let name = self.local_name(key);
        let held = self.unique_local("baCursorState".into());
        let item = self.unique_local("baPolled".into());
        let state = self.ty(self.check.expr_ty(owner))?;
        // Only this direction needs the stronger bound. Put it on the
        // projected cursor so forward-only IntoIterator impls keep working.
        let read = if let Some(owner) = reverse
            && self.key.args.is_none()
            && traits::projected_into_iter(self.tcx, payload)
        {
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [payload]));
            self.iterator_primitive(owner, method, "next_back");
            format!("{}.next_back(mut {name})", crate::types::trait_name(self.tcx, owner))
        } else {
            self.expr(poll)?
        };
        self.expr_substitutions.insert(poll.hir_id, item.clone());
        let continuation = self.expr(yes);
        self.expr_substitutions.remove(&poll.hir_id);
        let some = block(&[
            format!("let {item} = {read}"),
            format!("{place} = .Some(move {name})"),
            continuation?,
        ]);
        let fallback = no.map(|expr| self.expr(expr)).transpose()?.unwrap_or_else(|| "()".into());
        let none = block(&[format!("{place} = .None"), fallback]);
        Ok(Some(block(&[
            format!("let {held}: {state} = move {place}"),
            format!("match move {held} {{ .Some({name}) => {some}, .None => {none} }}"),
        ])))
    }

    // A generic payload cannot be copied to implement a mutable match.
    // Move it for a straight-line method call and snapshot, then restore it
    // before leaving either branch. No argument can inspect the owner.
    fn conditional_update_clone(
        &mut self,
        local: &'tcx hir::LetExpr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Option<Code> {
        let PatKind::Binding(hir::BindingMode::REF_MUT, key, _, None) =
            self.some_payload(local.pat)?.kind else { return None };
        let payload = self.program.types.option_payload(self.check.expr_ty(local.init))?;
        let E::Block(body, None) = yes.kind else { return None };
        let [stmt] = body.stmts else { return None };
        let hir::StmtKind::Semi(update) = stmt.kind else { return None };
        let E::MethodCall(_, receiver, args, _) = update.kind else { return None };
        let E::Call(some, [snapshot]) = body.expr?.kind else { return None };
        let E::MethodCall(_, value, [], _) = snapshot.kind else { return None };
        let ty::FnDef(ctor, _) = *self.check.expr_ty(some).kind() else { return None };
        let root = self.place_root(local.init)?;
        if !matches!(payload.kind(), ty::Param(_))
            || !self.local_field_place(local.init)
            || !self.direct_payload(local.init, key)
            || self.expr_local(receiver) != Some(key)
            || !matches!(*self.check.expr_ty_adjusted(receiver).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if inner == payload)
            || args.iter().any(|arg| self.expr_local(arg).is_none_or(|id| id == root || id == key)
                || !self.check.expr_adjustments(arg).is_empty())
            || self.expr_local(value) != Some(key)
            || !self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
            || self.check.type_dependent_def_id(snapshot.hir_id)? != self.tcx.lang_items().clone_fn()?
            || self.check.expr_ty(snapshot) != payload
            || self.check.expr_ty(yes) != self.check.expr_ty(local.init)
        {
            return None;
        }
        let mut setup = Vec::new();
        let place = self.exclusive_place(local.init, &mut setup).ok()??;
        if !setup.is_empty() { return None; }
        Some((|| {
            let item = self.local_name(key);
            let result = self.unique_local("baSnapshot".into());
            let state = self.ty(self.check.expr_ty(yes))?;
            let found = block(&[
                format!("let {result}: {state} = {}", self.expr(yes)?),
                format!("{place} = .Some(move {item})"),
                result,
            ]);
            let missing = block(&[
                format!("{place} = .None"),
                self.expr(no.ok_or("missing Option fallback")?)?,
            ]);
            Ok(format!("match move {place} {{ .Some({item}) => {found}, .None => {missing} }}"))
        })())
    }

    // Primitive Option payloads use a copy written back on exit and forbid
    // owner reads. Aggregate mutations write through at the mutation site
    // so a later owner read or replacement observes Rust's state.
    fn conditional_writeback(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        if let Some(result) = self.conditional_update_clone(local, yes, no) {
            return result.map(Some);
        }
        if let Some(payload) = self.enum_payload(local.init, local.pat)
            && self.direct_payload(local.init, payload.key)
        {
            let owner = self
                .exclusive_place(payload.place, &mut Vec::new())?
                .ok_or("unstable conditional owner")?;
            let name = self.ty(self.check.expr_ty(local.init).peel_refs())?;
            return self
                .conditional_payload(
                    payload.key,
                    &owner,
                    Some((&name, &payload.variant)),
                    yes,
                    no,
                    None,
                )
                .map(Some);
        }
        let mut receiver = local.init;
        let mut direct_reference = true;
        if let E::MethodCall(_, explicit, [], _) = local.init.kind {
            let Some(method) = self.check.type_dependent_def_id(local.init.hir_id) else {
                return Ok(None);
            };
            if self.tcx.item_name(method).as_str() == "as_mut" {
                if method.is_local() || self.tcx.trait_of_assoc(method).is_some() {
                    return Err("unsupported Option::as_mut".into());
                }
                let Some(method_impl) = self.tcx.impl_of_assoc(method) else {
                    return Err("unsupported Option::as_mut".into());
                };
                let impl_ty = self
                    .tcx
                    .type_of(method_impl)
                    .instantiate_identity()
                    .skip_normalization();
                if !matches!(impl_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
                {
                    return Err("unsupported Option::as_mut".into());
                }
                receiver = explicit;
                direct_reference = false;
            }
        }

        if direct_reference
            && !matches!(
                self.check.expr_ty(local.init).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Ok(None);
        }
        let PatKind::TupleStruct(ref path, [inner], dots) = local.pat.kind else {
            return Err("Option::as_mut pattern".into());
        };
        if dots.as_opt_usize().is_some() {
            return Err("Option::as_mut pattern".into());
        }
        let ctor = self
            .check
            .qpath_res(path, local.pat.hir_id)
            .opt_def_id()
            .ok_or("Option::as_mut pattern constructor")?;
        if !self
            .tcx
            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
        {
            return Err("Option::as_mut non-Some pattern".into());
        }
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else {
            return Err("Option::as_mut binding".into());
        };

        let payload = if direct_reference {
            let ty::Ref(_, option, hir::Mutability::Mut) = self.check.expr_ty(local.init).kind()
            else {
                return Ok(None);
            };
            let ty::Adt(out_def, out_args) = option.kind() else {
                return Ok(None);
            };
            if !self
                .tcx
                .is_lang_item(out_def.did(), crate::LangItem::Option)
            {
                return Ok(None);
            }
            out_args.type_at(0)
        } else {
            let ty::Adt(out_def, out_args) = self.check.expr_ty(local.init).kind() else {
                return Err("Option::as_mut output".into());
            };
            if !self
                .tcx
                .is_lang_item(out_def.did(), crate::LangItem::Option)
            {
                return Err("Option::as_mut output".into());
            }
            let ty::Ref(_, payload, hir::Mutability::Mut) = out_args.type_at(0).kind() else {
                return Err("Option::as_mut payload".into());
            };
            *payload
        };
        if direct_reference
            && let Some(code) = self.conditional_cursor_poll(local, key, payload, yes, no)?
        {
            return Ok(Some(code));
        }
        let boxed_payload = self.program.types.boxed_value(payload).is_some();
        let aggregate = payload.ty_adt_def().is_some_and(|def| {
            self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                || (def.did().is_local() && def.is_struct())
        }) && self.program.types.cloneable_data(payload);
        if direct_reference && !boxed_payload && !aggregate {
            // An explicit reborrow of a scalar Option field can use the
            // same writeback as as_mut(), including exits from the branch.
            if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = receiver.kind
                && matches!(place.kind, E::Field(..))
                && payload.is_primitive() && !wide_int(payload)
                && self.builtin_projection(place)
            {
                receiver = place;
            } else {
                return Ok(None);
            }
        }
        if (!payload.is_primitive() || wide_int(payload)) && !boxed_payload && !aggregate {
            return Err("non-scalar Option::as_mut payload".into());
        }
        let receiver_option = self.check.expr_ty(receiver).peel_refs();
        let ty::Adt(receiver_def, receiver_args) = receiver_option.kind() else {
            return Err("Option::as_mut receiver".into());
        };
        if !self
            .tcx
            .is_lang_item(receiver_def.did(), crate::LangItem::Option)
            || receiver_args.type_at(0) != payload
        {
            return Err("Option::as_mut receiver type".into());
        }
        let mut setup = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut setup)? else {
            return Err("Option::as_mut receiver place".into());
        };
        if !aggregate && !setup.is_empty() {
            return Err("computed Option::as_mut receiver".into());
        }
        let Some(root) = self.place_root(receiver) else {
            return Err("Option::as_mut receiver root".into());
        };

        if aggregate {
            let owner = match receiver.kind {
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) => place,
                _ => receiver,
            };
            if !self.builtin_projection(owner) {
                return Err("Option::as_mut receiver place".into());
            }
            // Capture the indices before matching so every store targets
            // the original slot, even after the index variable changes.
            let branch = self.conditional_payload(key, &place, None, yes, no, None)?;
            return Ok(Some(with_setup(setup, branch)));
        }

        let mut scan = OptionAsMutScan {
            check: &self.check,
            key,
            root,
            allowed: HashSet::new(),
            methods: Vec::new(),
            defer_writeback: boxed_payload,
            replacements: Vec::new(),
            owner_calls: Vec::new(),
            violation: false,
        };
        intravisit::walk_expr(&mut scan, yes);
        if scan.violation
            || (!boxed_payload
                && !scan
                    .methods
                    .iter()
                    .all(|id| self.integer_impl(*id).is_some()))
        {
            return Err("unsafe Option::as_mut alias use".into());
        }

        let serial = local.init.hir_id.local_id.as_u32();
        let source = self.unique_local(format!("baAsMSrc{serial}"));
        if boxed_payload {
            let replacements = scan.replacements;
            let owner_calls = scan.owner_calls;
            self.ty(payload)?;
            let none = no
                .map(|e| self.direct_value(e))
                .transpose()?
                .unwrap_or_else(|| "()".into());
            let mut lines = Vec::new();
            if replacements.is_empty() && owner_calls.is_empty() {
                lines.push(format!("defer {place} = .Some({source})"));
            } else {
                // A direct assignment to *owner ends the payload loan. Rust
                // evaluates the RHS first: if it exits early, the loan must
                // still write back the original (possibly mutated) Box.
                if !direct_reference || self.expr_local(receiver) != Some(root)
                    || !self.fixed_local(receiver)
                    || self.branch_node(receiver_option).is_none()
                {
                    return Err("unsafe Option::as_mut alias use".into());
                }
                let changed = self.unique_local(format!("baReplaced{serial}"));
                // A take through the fixed owner ends the payload loan.
                // Flush once, then all further takes observe the live slot.
                for (site, id) in owner_calls {
                    if !self.real_option_method(id, "take") {
                        return Err("unsafe Option::as_mut alias use".into());
                    }
                    let ty = self.ty(receiver_option)?;
                    self.expr_substitutions.insert(site, block(&[
                        format!("if !{changed} {{ {place} = .Some(std.Box.new({source}.take())); {changed} = true }}"),
                        format!("std.mem.replace(mut {place}, {ty}.None)"),
                    ]));
                }
                for site in replacements {
                    self.payload_stores.insert(site, format!("{changed} = true"));
                }
                lines.push(format!("let {changed} = false"));
                lines.push(format!("defer {{ if !{changed} {{ {place} = .Some({source}) }} }}"));
            }
            let saved = self.bindings.insert(key, source.clone());
            let value_ty = self.check.expr_ty(yes);
            let lowered = if value_ty.is_unit() {
                self.expr(yes)
            } else {
                self.direct_value(yes)
            };
            match saved {
                Some(previous) => {
                    self.bindings.insert(key, previous);
                }
                None => {
                    self.bindings.remove(&key);
                }
            }
            lines.push(lowered?);
            let arm = block(&lines);
            return Ok(Some(format!(
                "match move std.mem.replace(mut {place}, .None) {{ .Some({source}) => {arm}, .None => {none} }}"
            )));
        }
        let copy = self.unique_local(format!("baAsMCopy{serial}"));
        let enum_ty = self.ty(receiver_option)?;
        let payload_ty = self.ty(payload)?;
        let store = format!("{place} = {enum_ty}.Some({copy})");
        let saved = self.bindings.insert(key, copy.clone());
        self.writebacks.push(ActiveWriteback {
            key,
            store: store.clone(),
        });
        let value_ty = self.check.expr_ty(yes);
        let lowered = if value_ty.is_unit() {
            self.expr(yes)
        } else {
            self.direct_value(yes)
        };
        self.writebacks.pop();
        match saved {
            Some(previous) => {
                self.bindings.insert(key, previous);
            }
            None => {
                self.bindings.remove(&key);
            }
        }
        let yes_code = lowered?;
        let mut lines = vec![format!("let {copy}: {payload_ty} = {source}")];
        if value_ty.is_unit() {
            lines.extend([yes_code, store]);
        } else if value_ty.is_never() {
            // Every exit already stored the copy.
            lines.push(yes_code);
        } else {
            let value = self.unique_local(format!("baAsMValue{serial}"));
            lines.extend([format!("let {value} = {yes_code}"), store, value]);
        }
        let arm = block(&lines);
        let none = no
            .map(|e| self.direct_value(e))
            .transpose()?
            .unwrap_or_else(|| "()".into());
        Ok(Some(format!(
            "match {place} {{ .Some({source}) => {arm}, .None => {none} }}"
        )))
    }

    // assert_eq! and assert_ne! expand to a match on a tuple of two shared
    // references whose single arm panics through core::panicking::
    // panic_assert_failed when the comparison fails. Blood cannot represent
    // the reference tuple or the AssertKind payload, but the whole shape is
    // exactly `assert (left == right)` — or `!=` — because the panic
    // diverges and the payload values are effect-free borrows. Operands are
    // evaluated once each in tuple order, matching the macro. A non-
    // primitive operand could use a diverging user PartialEq, and any other
    // deviation from the shape is not an assertion.
    fn assert_macro_comparison(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let miss = Ok(None);
        let [arm] = arms else {
            return miss;
        };
        if arm.guard.is_some() {
            return miss;
        }
        let E::Tup(pair) = head.kind else {
            return miss;
        };
        let [left_ref, right_ref] = pair else {
            return miss;
        };
        let (E::AddrOf(_, hir::Mutability::Not, left), E::AddrOf(_, hir::Mutability::Not, right)) =
            (left_ref.kind, right_ref.kind)
        else {
            return miss;
        };
        let PatKind::Tuple(pats, _) = arm.pat.kind else {
            return miss;
        };
        let [pl, pr] = pats else {
            return miss;
        };
        let (
            PatKind::Binding(hir::BindingMode::NONE, kl, _, None),
            PatKind::Binding(hir::BindingMode::NONE, kr, _, None),
        ) = (pl.kind, pr.kind)
        else {
            return miss;
        };
        let body = match arm.body.kind {
            E::Block(block, None) => {
                if let Some(tail) = block.expr {
                    if !block.stmts.is_empty() {
                        return miss;
                    }
                    tail
                } else if let [only] = block.stmts {
                    match only.kind {
                        StmtKind::Expr(e) | StmtKind::Semi(e) => e,
                        _ => return miss,
                    }
                } else {
                    return miss;
                }
            }
            _ => arm.body,
        };
        let E::If(cond, then, None) = body.kind else {
            return miss;
        };
        // assert_eq panics on `!(l == r)`, assert_ne on `l == r` or
        // `!(l != r)` depending on the macro version. The assertion is the
        // negation of the panic condition either way.
        let (cmp, invert) = match cond.kind {
            E::Unary(UnOp::Not, inner) => (inner, false),
            _ => (cond, true),
        };
        let E::Binary(op, bl, br) = cmp.kind else {
            return miss;
        };
        let operator = match (op.node, invert) {
            (hir::BinOpKind::Eq, false) | (hir::BinOpKind::Ne, true) => "==",
            (hir::BinOpKind::Ne, false) | (hir::BinOpKind::Eq, true) => "!=",
            _ => return miss,
        };
        let deref_of = |e: &'tcx Expr<'tcx>, key: hir::HirId| {
            let E::Unary(UnOp::Deref, inner) = e.kind else {
                return false;
            };
            let E::Path(ref path) = inner.kind else {
                return false;
            };
            matches!(
                self.check.qpath_res(path, inner.hir_id),
                Res::Local(id) if id == key
            )
        };
        if !((deref_of(bl, kl) && deref_of(br, kr)) || (deref_of(bl, kr) && deref_of(br, kl))) {
            return miss;
        }
        let mut scan = PanicAssertScan {
            tcx: self.tcx,
            check: &self.check,
            found: false,
        };
        intravisit::walk_expr(&mut scan, then);
        if !scan.found {
            return miss;
        }
        for operand in [left, right] {
            let ty = self.check.expr_ty_adjusted(operand);
            if !ty.is_primitive() && !ty.is_str() {
                return miss;
            }
        }
        if operator == "!="
            && let Some(bound) = self.refill_limit(head, left, right)
        {
            return Ok(Some(format!(
                "{{ assert ({} < {}) }}",
                self.direct_value(left)?,
                self.expr(bound)?
            )));
        }
        Ok(Some(format!(
            "{{ assert ({} {} {}) }}",
            self.direct_value(left)?,
            operator,
            self.direct_value(right)?
        )))
    }

    // A ref mut binding on a local enum matched by value cannot write
    // through in Blood, because the payload is copied. The exact rewrite is
    // a functional reconstruction: copy the payload, run the arm against the
    // copy, then assign the enum back with the final payload. It applies
    // only when the binding never escapes the arm undereferenced, the
    // scrutinee is never read inside the arm, and the arm cannot exit early.

    // Display::fmt writes into an append-only memory buffer that can never
    // fail. The exact translation is a function returning the written text:
    // writes become pushes onto a local buffer in evaluation order, and the
    // final buffer is the result. A Display implementation that can return
    // Err does not fit this model, so any non-append use of the formatter or
    // Result stays unsupported rather than mistranslated.
    pub fn fmt_root(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let mut formatter = None;
        for param in body.params {
            let ty = self.check.pat_ty(param.pat);
            if crate::types::fmt_sink(self.tcx, ty.peel_refs())
                && let PatKind::Binding(_, key, _, None) = param.pat.kind
            {
                formatter = Some(key);
            }
        }
        let Some(key) = formatter else {
            return Err("fmt without formatter".into());
        };
        let buf = self.unique_local(format!("baFmtText{}", e.hir_id.local_id.as_u32()));
        self.fmt_target = Some((key, buf.clone()));
        let E::Block(b, None) = e.kind else {
            return Err("fmt body shape".into());
        };
        let mut lines = vec![format!("let {buf} = \"\".clone()")];
        lines.extend(self.statement_lines(b)?);
        if let Some(tail) = b.expr {
            self.fmt_tail(tail, &mut lines)?;
        }
        self.fmt_lets.clear();
        self.fmt_debug_builders.clear();
        lines.push(buf);
        Ok(block(&lines))
    }

    fn fmt_tail(&mut self, tail: &'tcx Expr<'tcx>, lines: &mut Vec<String>) -> Result<(), String> {
        // The tail is either a write, a nested fmt forward, control flow over
        // those, or the final `Ok(())`. Everything evaluates for its pushes
        // only; the written text is the buffer.
        if self.fmt_ok_unit(tail) {
            return Ok(());
        }
        let value = self.expr(tail)?;
        lines.push(value);
        Ok(())
    }

    fn enum_pattern_variant(
        &self,
        pat: &hir::Pat<'tcx>,
        def: ty::AdtDef<'tcx>,
    ) -> Option<(rustc_abi::VariantIdx, bool)> {
        let (id, payload_covered) = match pat.kind {
            PatKind::Expr(value) if matches!(value.kind, PatExprKind::Path(_)) => {
                let PatExprKind::Path(ref path) = value.kind else {
                    unreachable!()
                };
                (
                    self.check.qpath_res(path, value.hir_id).opt_def_id()?,
                    true,
                )
            }
            PatKind::TupleStruct(ref path, parts, _) => (
                self.check.qpath_res(path, pat.hir_id).opt_def_id()?,
                parts.iter().all(|part| self.irrefutable_tuple_pattern(part)),
            ),
            PatKind::Struct(ref path, fields, _) => (
                self.check.qpath_res(path, pat.hir_id).opt_def_id()?,
                fields.iter().all(|field| self.irrefutable_tuple_pattern(field.pat)),
            ),
            _ => return None,
        };
        def.variants().iter_enumerated().find_map(|(index, variant)| {
            let same = variant.def_id == id
                || variant.ctor.is_some_and(|(_, ctor)| ctor == id);
            if !same {
                return None;
            }
            let covered = payload_covered
                && match pat.kind {
                    PatKind::TupleStruct(_, parts, dots) => {
                        dots.as_opt_usize().is_some() || parts.len() == variant.fields.len()
                    }
                    PatKind::Struct(_, fields, rest) => {
                        rest.is_some() || fields.len() == variant.fields.len()
                    }
                    _ => variant.fields.is_empty(),
                };
            Some((index, covered))
        })
    }

    // Rust permits unreachable trailing arms (including the wildcard in
    // matches!), but Blood rejects them. Count only unguarded constructors
    // whose payload is irrefutable. Descend through alternatives, never
    // through fields that might themselves contain the same enum.
    fn reachable_enum_arms(
        &self,
        head: &Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> &'tcx [hir::Arm<'tcx>] {
        let ty::Adt(def, _) = self.check.expr_ty(head).peel_refs().kind() else {
            return arms;
        };
        if !def.is_enum()
            || def.variants().is_empty()
            || (!def.did().is_local() && def.is_variant_list_non_exhaustive())
        {
            return arms;
        }
        let mut covered = HashSet::new();
        for (index, arm) in arms.iter().enumerate() {
            if index + 1 == arms.len() {
                break;
            }
            if arm.guard.is_some() {
                continue;
            }
            arm.pat.walk(|pat| {
                if let Some((variant, true)) = self.enum_pattern_variant(pat, *def) {
                    covered.insert(variant);
                }
                matches!(pat.kind, PatKind::Or(_))
            });
            if covered.len() == def.variants().len() {
                return &arms[..=index];
            }
        }
        arms
    }

    // In an append-only fmt match, an unconditional whole-value fallback
    // binding cannot carry any variant already covered by an unguarded,
    // irrefutable arm. Record the complement for dynamic Display evaluation
    // of that exact binding; guarded or refutable arms prove no exclusion.
    fn fmt_match_binding_constraint(
        &self,
        head: &Expr<'tcx>,
        arms: &[hir::Arm<'tcx>],
        index: usize,
    ) -> Option<(hir::HirId, Vec<u128>)> {
        let arm = arms.get(index)?;
        // `name @ pattern` admits only the variants its pattern spells out.
        if let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, Some(inner)) =
            arm.pat.kind
            && let ty::Adt(def, _) = self.check.expr_ty(head).peel_refs().kind()
            && def.is_enum()
        {
            let alternatives = match inner.kind {
                PatKind::Or(items) => items,
                _ => std::slice::from_ref(inner),
            };
            return alternatives
                .iter()
                .map(|pat| {
                    self.enum_pattern_variant(pat, *def)
                        .map(|(variant, _)| def.discriminant_for_variant(self.tcx, variant).val)
                })
                .collect::<Option<Vec<_>>>()
                .map(|allowed| (key, allowed));
        }
        if self.fmt_target.is_none() {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, None) =
            arm.pat.kind
        else {
            return None;
        };
        if arm.guard.is_some() {
            return None;
        }
        let ty::Adt(def, _) = self.check.expr_ty(head).peel_refs().kind() else {
            return None;
        };
        if !def.is_enum() {
            return None;
        }
        let mut excluded = Vec::new();
        for prior in &arms[..index] {
            if prior.guard.is_some() {
                continue;
            }
            if let Some((variant, covered)) = self.enum_pattern_variant(prior.pat, *def)
                && covered
            {
                excluded.push(def.discriminant_for_variant(self.tcx, variant).val);
            }
        }
        if excluded.is_empty() {
            return None;
        }
        let allowed = def
            .discriminants(self.tcx)
            .map(|(_, discr)| discr.val)
            .filter(|value| !excluded.contains(value))
            .collect::<Vec<_>>();
        Some((key, allowed))
    }

    // A closure that only appends to the formatter always returns Ok(()).
    fn fmt_writer_closure(&self, e: &Expr<'tcx>) -> bool {
        let E::Closure(closure) = e.kind else { return false };
        if self.fmt_target.is_none() {
            return false;
        }
        let ty::Closure(_, parts) = *self.check.expr_ty(e).kind() else { return false };
        if !result_parts(self.tcx, parts.as_closure().sig().skip_binder().output())
            .is_some_and(|(value, error)| value.is_unit()
                && matches!(error.kind(), ty::Adt(def, _)
                    if matches!(self.tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error")))
        {
            return false;
        }
        match self.tcx.hir_body(closure.body).value.kind {
            E::Block(block, None) => block.expr
                .is_some_and(|tail| self.fmt_ok_unit(tail) || self.fmt_buffer_write(tail)),
            _ => false,
        }
    }

    pub(super) fn fmt_closure_call(
        &mut self,
        closure: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !self.fmt_writer_closure(closure) {
            return Ok(None);
        }
        let E::Closure(closure) = closure.kind else { return Ok(None) };
        let body = self.tcx.hir_body(closure.body);
        let E::Block(inner, None) = body.value.kind else { return Ok(None) };
        let mut lines = Vec::new();
        for (param, arg) in body.params.iter().zip(args) {
            let ty = self.check.expr_ty_adjusted(arg);
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
                return Err("fmt closure parameter".into());
            };
            if !ty.is_primitive() {
                return Err("non-scalar closure argument".into());
            }
            let name = self.unique_local(format!("baArg{}", arg.hir_id.local_id.as_u32()));
            lines.push(format!("let {name}: {} = {}", self.ty(ty)?, self.expr(arg)?));
            self.bindings.insert(key, name);
        }
        let outer = std::mem::replace(&mut self.in_closure, true);
        let lowered = (|| {
            lines.extend(self.statement_lines(inner)?);
            if let Some(tail) = inner.expr {
                self.fmt_tail(tail, &mut lines)?;
            }
            Ok::<_, String>(block(&lines))
        })();
        self.in_closure = outer;
        lowered.map(Some)
    }

    fn fmt_ok_unit(&self, e: &Expr<'tcx>) -> bool {
        let E::Call(fun, [value]) = e.kind else {
            return false;
        };
        if !matches!(value.kind, E::Tup([])) {
            return false;
        }
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        self.tcx
            .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultOk)
            || self.tcx.is_lang_item(id, crate::LangItem::ResultOk)
    }

    // A match of writes has the same infallible result as a single write
    // to our text buffer. A user-supplied fmt::Result can still be Err.
    fn fmt_buffer_write(&self, expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Block(block, None) if block.stmts.is_empty() => {
                block.expr.is_some_and(|tail| self.fmt_buffer_write(tail))
            }
            E::Match(_, arms, MatchSource::Normal) => {
                !arms.is_empty() && arms.iter().all(|arm| self.fmt_buffer_write(arm.body))
            }
            E::MethodCall(_, receiver, [_], _) if self.fmt_param_use(receiver) => {
                self.check.type_dependent_def_id(expr.hir_id).is_some_and(|method| {
                    if !matches!(self.tcx.item_name(method).as_str(), "write_fmt" | "write_str") {
                        return false;
                    }
                    if !method.is_local() && self.tcx.trait_of_assoc(method).is_none() {
                        return true;
                    }
                    let (target, _) = self.resolved(method, self.check.node_args(expr.hir_id));
                    target.is_local() && self.forwards_fmt_write(target)
                })
            }
            // The callee is lowered under the same infallible model.
            E::MethodCall(_, _, [sink], _) if self.fmt_param_use(sink) => {
                self.check.type_dependent_def_id(expr.hir_id).is_some_and(|method| {
                    let (target, types) = self.resolved(method, self.check.node_args(expr.hir_id));
                    target.is_local()
                        && !types.has_non_region_param()
                        && normalized_signature(self.tcx, Key {
                            id: target,
                            args: Some(self.tcx.erase_and_anonymize_regions(types)),
                            array_views: 0,
                        }).is_ok_and(|sig| crate::types::fmt_sink_signature(self.tcx, sig))
                })
            }
            E::Call(fun, _) => matches!(fun.kind, E::Path(ref path)
                if matches!(self.check.qpath_res(path, fun.hir_id), Res::Local(key)
                    if self.local_closures.get(&key).is_some_and(|c| self.fmt_writer_closure(c)))),
            _ => false,
        }
    }

    // Is this expression a use of the formatter parameter?
    fn fmt_param_use(&self, e: &Expr<'tcx>) -> bool {
        let Some((key, _)) = self.fmt_target else {
            return false;
        };
        match e.kind {
            E::Path(ref path) => matches!(
                self.check.qpath_res(path, e.hir_id),
                Res::Local(id) if id == key || self.fmt_aliases.contains(&id)
            ),
            E::DropTemps(inner) | E::Use(inner, _) => self.fmt_param_use(inner),
            E::Unary(UnOp::Deref, inner) => self.fmt_param_use(inner),
            E::AddrOf(_, _, inner) => self.fmt_param_use(inner),
            _ => false,
        }
    }

    // Builders append directly to the formatter and only retain whether
    // a previous field or entry has already emitted an opening delimiter.
    fn fmt_debug_builder(&self, e: &Expr<'tcx>) -> Option<&DebugBuilder> {
        match e.kind {
            E::Path(ref path) => match self.check.qpath_res(path, e.hir_id) {
                Res::Local(id) => self.fmt_debug_builders.get(&id),
                _ => None,
            },
            E::DropTemps(inner) | E::Use(inner, _) | E::AddrOf(_, _, inner) => {
                self.fmt_debug_builder(inner)
            }
            E::Unary(UnOp::Deref, inner) if self.check.type_dependent_def_id(e.hir_id).is_none() => {
                self.fmt_debug_builder(inner)
            }
            _ => None,
        }
    }

    fn bind_debug_argument(
        &mut self,
        mut arg: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(Ty<'tcx>, String), String> {
        while let E::AddrOf(_, _, inner) = arg.kind {
            arg = inner;
        }
        let ty = self.check.expr_ty(arg);
        let local = self.unique_local(format!("baFmtArg{}", arg.hir_id.local_id.as_u32()));
        let code = self.expr(arg)?;
        lines.push(format!("let {local}: {} = {code}", self.ty(ty)?));
        Ok((ty, local))
    }

    fn fmt_struct_fields(
        &mut self,
        buf: &str,
        call: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let mut fields = Vec::new();
        let mut at = call;
        while let E::MethodCall(_, inner, [label, value], _) = at.kind
            && let Some(method) = self.check.type_dependent_def_id(at.hir_id)
            && !method.is_local()
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.item_name(method).as_str() == "field"
        {
            fields.push((label, value));
            at = inner;
        }
        let Some(DebugBuilder::Struct(first)) = self.fmt_debug_builder(at) else {
            return Ok(None);
        };
        // Only erase the builder reference if the last field discards it.
        if !matches!(self.tcx.hir_parent_iter(call.hir_id).next(),
            Some((_, hir::Node::Stmt(stmt))) if matches!(stmt.kind, StmtKind::Semi(_)))
        {
            return Err("escaping debug builder".into());
        }
        let mut lines = vec![];
        let first = first.clone();
        for (label, value) in fields.into_iter().rev() {
            let E::Lit(lit) = label.kind else { return Err("fmt debug field name".into()) };
            let LitKind::Str(label, _) = lit.node else { return Err("fmt debug field name".into()) };
            // A field expression can transfer control before the call.
            // Evaluate it before writing even the opening delimiter.
            let (ty, text) = if Self::fmt_repeatable_through_refs(value) {
                (self.check.expr_ty(value), self.expr(value)?)
            } else {
                self.bind_debug_argument(value, &mut lines)?
            };
            lines.push(format!(
                "if {first} {{ {buf}.push(\" {{ \")\n{first} = false }} else {{ {buf}.push(\", \") }}"
            ));
            lines.push(format!("{buf}.push(\"{}: \")", Self::fmt_escape(label.as_str())));
            self.fmt_debug_push_typed(buf, ty, text, &mut lines)?;
        }
        Ok(Some(block(&lines)))
    }

    fn fmt_buffer(&self) -> Option<String> {
        self.fmt_target.as_ref().map(|(_, buf)| buf.clone())
    }

    // One template hole: the args-array position plus the format spec, when
    // the hole carries one. Counts are (indirect, value): indirect counts
    // index into the args array as usize arguments.
    // The encoding is the compiler's binary template: literal chunks are a
    // length byte below 0x80 (or 0x80 plus a u16 length) followed by UTF-8,
    // holes start at 0xC0 with option bits for a flags word, width,
    // precision and explicit position, and a zero byte terminates.
    fn fmt_template(bytes: &[u8]) -> Option<Vec<FmtToken>> {
        Self::fmt_template_with_debug(bytes, false)
    }

    fn fmt_template_with_debug(bytes: &[u8], pretty: bool) -> Option<Vec<FmtToken>> {
        let mut tokens = Vec::new();
        let mut at = 0;
        let mut implicit = 0u16;
        while at < bytes.len() {
            let byte = bytes[at];
            if byte == 0 {
                return if at == bytes.len() - 1 {
                    Some(tokens)
                } else {
                    None
                };
            }
            if byte < 0x80 {
                let len = byte as usize;
                at += 1;
                if at + len > bytes.len() {
                    return None;
                }
                let piece = std::str::from_utf8(&bytes[at..at + len]).ok()?;
                tokens.push(FmtToken::Lit(piece.to_string()));
                at += len;
                continue;
            }
            if byte == 0x80 {
                if at + 2 >= bytes.len() {
                    return None;
                }
                let len = u16::from_le_bytes([bytes[at + 1], bytes[at + 2]]) as usize;
                at += 3;
                if len == 0 || at + len > bytes.len() {
                    return None;
                }
                let piece = std::str::from_utf8(&bytes[at..at + len]).ok()?;
                tokens.push(FmtToken::Lit(piece.to_string()));
                at += len;
                continue;
            }
            if byte < 0xC0 {
                return None;
            }
            at += 1;
            let bits = byte - 0xC0;
            let mut spec = FmtSpec::default();
            let mut has_spec = false;
            if bits & 1 != 0 {
                if at + 4 > bytes.len() {
                    return None;
                }
                let flags =
                    u32::from_le_bytes([bytes[at], bytes[at + 1], bytes[at + 2], bytes[at + 3]]);
                at += 4;
                let fill = flags & 0x1F_FFFF;
                if fill > 0x10FFFF || (0xD800..0xE000).contains(&fill) {
                    return None;
                }
                spec.fill = fill;
                spec.sign_plus = flags & (1 << 21) != 0;
                spec.zero_pad = flags & (1 << 24) != 0;
                spec.debug_hex_upper = match (flags >> 25) & 3 {
                    0 => None,
                    1 => Some(false),
                    2 => Some(true),
                    _ => return None,
                };
                spec.alternate = flags & (1 << 23) != 0;
                // Only typed formatting handles pretty Debug indentation.
                if flags & (1 << 22) != 0
                    || (!pretty && spec.alternate && spec.debug_hex_upper.is_none())
                {
                    return None;
                }
                spec.align = ((flags >> 29) & 3) as u8;
                // The pinned rustc omits the two count bytes for a literal
                // zero. The precision-present flag still distinguishes .0
                // from an unspecified precision.
                if flags & (1 << 28) != 0 {
                    spec.precision = Some(0);
                }
                has_spec = true;
            }
            if bits & 2 != 0 {
                if at + 2 > bytes.len() {
                    return None;
                }
                spec.width = Some((
                    bits & 16 != 0,
                    u16::from_le_bytes([bytes[at], bytes[at + 1]]),
                ));
                at += 2;
                has_spec = true;
            }
            if spec.precision.is_some() || bits & 4 != 0 {
                // Accept only literal precision in the typed format/print
                // path. Fill and alignment are inert without a width.
                if !pretty || spec.width.is_some() || spec.sign_plus || spec.zero_pad
                    || spec.alternate || spec.debug_hex_upper.is_some()
                    || bits & 32 != 0
                {
                    return None;
                }
                if bits & 4 != 0 {
                    if at + 2 > bytes.len() {
                        return None;
                    }
                    spec.precision = Some(u16::from_le_bytes([bytes[at], bytes[at + 1]]));
                    at += 2;
                }
                has_spec = true;
            }
            let position = if bits & 8 != 0 {
                if at + 2 > bytes.len() {
                    return None;
                }
                let pos = u16::from_le_bytes([bytes[at], bytes[at + 1]]);
                at += 2;
                pos
            } else {
                implicit
            };
            implicit = position + 1;
            tokens.push(FmtToken::Hole {
                position,
                spec: if has_spec { Some(spec) } else { None },
            });
        }
        None
    }

    fn inherent_lang_method(
        tcx: TyCtxt<'tcx>,
        id: DefId,
        owner_lang: crate::LangItem,
        names: &[&str],
    ) -> bool {
        if tcx.trait_of_assoc(id).is_some() || !names.contains(&tcx.item_name(id).as_str()) {
            return false;
        }
        let Some(imp) = tcx.impl_of_assoc(id) else {
            return false;
        };
        let self_ty = tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization();
        matches!(
            self_ty.kind(),
            ty::Adt(def, _) if tcx.is_lang_item(def.did(), owner_lang)
        )
    }

    fn fmt_escape(text: &str) -> String {
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '$' => out.push_str("$$"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    out.push_str(&format!("\\u{{{:x}}}", c as u32))
                }
                _ => out.push(c),
            }
        }
        out
    }

    // Template positions index the constructor array, not the source tuple.
    fn fmt_parse_write(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Option<(Vec<FmtToken>, Vec<FmtCtor>, FmtOperands<'tcx>)> {
        self.fmt_parse_with_debug(e, false)
    }

    fn fmt_parse_with_debug(
        &self,
        mut e: &'tcx Expr<'tcx>,
        pretty: bool,
    ) -> Option<(Vec<FmtToken>, Vec<FmtCtor>, FmtOperands<'tcx>)> {
        // Only scan rustc's format_args! expansion. Searching a projection,
        // call or statement block can discard effects or select another template.
        while let E::Block(block, None) = e.kind
            && block.stmts.is_empty()
            && block.rules == hir::BlockCheckMode::DefaultBlock
        {
            e = block.expr?;
        }
        if let E::Call(fun, [arg]) = e.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && Self::inherent_lang_method(
                self.tcx,
                id,
                crate::LangItem::FormatArguments,
                &["from_str", "from_str_nonconst"],
            )
            && let E::Lit(lit) = arg.kind
            && let LitKind::Str(text, _) = lit.node
        {
            return Some((
                vec![FmtToken::Lit(text.as_str().to_string())],
                vec![],
                FmtOperands {
                    values: vec![],
                    field_by_ctor: vec![],
                },
            ));
        }
        // With operands, two super lets bind the source tuple and constructor
        // array before the compiler-generated unsafe Arguments::new call.
        let E::Block(block, None) = e.kind else {
            return None;
        };
        let tail = if block.stmts.is_empty() {
            block
        } else {
            let [first, second] = block.stmts else {
                return None;
            };
            if !matches!(first.kind, StmtKind::Let(local) if local.super_.is_some())
                || !matches!(second.kind, StmtKind::Let(local) if local.super_.is_some())
            {
                return None;
            }
            let E::Block(tail, None) = block.expr?.kind else {
                return None;
            };
            tail
        };
        if tail.rules != hir::BlockCheckMode::UnsafeBlock(hir::UnsafeSource::CompilerGenerated) {
            return None;
        }

        struct Scan<'a, 'tcx> {
            check: &'a Checked<'tcx>,
            tcx: TyCtxt<'tcx>,
            template: Option<Vec<u8>>,
            args: Vec<(FmtCtor, &'tcx Expr<'tcx>)>,
            tuple: Vec<&'tcx Expr<'tcx>>,
            bad: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                match e.kind {
                    E::Tup(items)
                        if self.tuple.is_empty()
                            && !items.is_empty()
                            && items.iter().all(|item| matches!(item.kind, E::AddrOf(..))) =>
                    {
                        // The outermost operand tuple, first in pre-order.
                        // Its elements hold nested expansions, so only this
                        // one is recorded.
                        for item in items {
                            let E::AddrOf(_, _, inner) = item.kind else {
                                unreachable!()
                            };
                            self.tuple.push(inner);
                        }
                        return;
                    }
                    E::Call(fun, args) => {
                        if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() {
                            if Lower::inherent_lang_method(
                                self.tcx,
                                id,
                                crate::LangItem::FormatArguments,
                                &["new"],
                            ) {
                                // The template is the direct first argument;
                                // nested expansions carry their own and are
                                // never reached here.
                                if self.template.is_none()
                                    && let Some(first) = args.first()
                                    && let E::Lit(lit) = first.kind
                                    && let LitKind::ByteStr(ref bytes, ..) = lit.node
                                {
                                    self.template = Some(bytes.as_byte_str().to_vec());
                                }
                                // The constructors live in the remaining
                                // arguments; the template itself is inert.
                                for rest in &args[1..] {
                                    self.visit_expr(rest);
                                }
                                return;
                            }
                            if Lower::inherent_lang_method(
                                self.tcx,
                                id,
                                crate::LangItem::FormatArgument,
                                &[
                                    "new_display",
                                    "new_debug",
                                    "from_usize",
                                    "new_binary",
                                    "new_octal",
                                    "new_lower_hex",
                                    "new_upper_hex",
                                    "new_lower_exp",
                                    "new_upper_exp",
                                ],
                            ) {
                                let name = self.tcx.item_name(id);
                                let ctor = match name.as_str() {
                                    "new_display" => FmtCtor::Display,
                                    "new_debug" => FmtCtor::Debug,
                                    "from_usize" => FmtCtor::Usize,
                                    "new_binary" => FmtCtor::Binary,
                                    "new_octal" => FmtCtor::Octal,
                                    "new_lower_hex" => FmtCtor::LowerHex,
                                    "new_upper_hex" => FmtCtor::UpperHex,
                                    "new_lower_exp" => FmtCtor::LowerExp,
                                    "new_upper_exp" => FmtCtor::UpperExp,
                                    _ => {
                                        self.bad = true;
                                        return;
                                    }
                                };
                                if let [arg] = args {
                                    self.args.push((ctor, arg));
                                } else {
                                    self.bad = true;
                                }
                                // Do not descend into the operand: nested
                                // format expansions inside it have their own
                                // template, tuple and constructors.
                                return;
                            }
                        }
                    }
                    _ => (),
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            check: &self.check,
            tcx: self.tcx,
            template: None,
            args: Vec::new(),
            tuple: Vec::new(),
            bad: false,
        };
        intravisit::walk_expr(&mut scan, e);
        if scan.bad {
            return None;
        }
        let template = Self::fmt_template_with_debug(scan.template.as_deref()?, pretty)?;
        if scan.args.is_empty() && template.iter().any(|t| matches!(t, FmtToken::Hole { .. })) {
            return None;
        }
        let ctors: Vec<FmtCtor> = scan.args.iter().map(|(ctor, _)| *ctor).collect();
        let operands = if scan.tuple.is_empty() {
            // With inline borrows the constructor array itself evaluates the
            // expressions in order.
            let values = scan
                .args
                .iter()
                .map(|(_, arg)| match arg.kind {
                    E::AddrOf(_, _, inner) => Some(inner),
                    _ => None,
                })
                .collect::<Option<Vec<_>>>()?;
            FmtOperands {
                field_by_ctor: (0..values.len()).collect(),
                values,
            }
        } else {
            let field_by_ctor = scan
                .args
                .iter()
                .map(|(_, arg)| match arg.kind {
                    E::Field(_, name) => name.as_str().parse().ok(),
                    _ => None,
                })
                .collect::<Option<Vec<usize>>>()?;
            if field_by_ctor.iter().any(|&field| field >= scan.tuple.len()) {
                return None;
            }
            FmtOperands {
                values: scan.tuple,
                field_by_ctor,
            }
        };
        // Validate hole positions and constructor roles: usize constructors
        // feed widths only, never holes.
        for token in &template {
            if let FmtToken::Hole { position, spec } = token {
                let at = *position as usize;
                if at >= ctors.len() || ctors[at] == FmtCtor::Usize {
                    return None;
                }
                if let Some(spec) = spec
                    && let Some((true, width_at)) = spec.width
                {
                    let at = width_at as usize;
                    if at >= ctors.len() || ctors[at] != FmtCtor::Usize {
                        return None;
                    }
                }
            }
        }
        Some((template, ctors, operands))
    }

    // Render the holes of one template. Operands are bound once in order
    // before any literal is written, exactly like the macro evaluates them;
    // holes then reference the bound text by position, so reuse and
    // reordering cannot duplicate side effects.
    fn fmt_emit(
        &mut self,
        buf: &str,
        tokens: &[FmtToken],
        ctors: Vec<FmtCtor>,
        operands: FmtOperands<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let mut fields = Vec::with_capacity(operands.values.len());
        let mut escaped_scalars = vec![false; operands.values.len()];
        let mut display_only = vec![true; operands.values.len()];
        for (ctor, &field) in ctors.iter().zip(&operands.field_by_ctor) {
            display_only[field] &= *ctor == FmtCtor::Display;
        }
        for (index, value) in operands.values.into_iter().enumerate() {
            let mut ty = self.check.expr_ty_adjusted(value).peel_refs();
            let text = if display_only[index]
                && let Some(escaped) = self.fmt_char_escape(value)?
            {
                escaped_scalars[index] = true;
                ty = self.tcx.types.str_;
                let name = self.unique_local(format!("baFmtArg{index}"));
                lines.push(format!("let {name}: str = {escaped}"));
                name
            } else if Self::fmt_repeatable(value) {
                self.expr(value)?
            } else {
                let name = self.unique_local(format!("baFmtArg{index}"));
                let init = self.expr(value)?;
                // A temporary &str may be a view into the same String as
                // the next operand. End its loan before evaluating that one.
                let init = if ty.is_str() {
                    format!("({init}).clone()")
                } else {
                    init
                };
                let annotated = self.ty(ty)?;
                lines.push(format!("let {name}: {annotated} = {init}"));
                name
            };
            fields.push((ty, text, value));
        }
        let bound: Vec<_> = operands
            .field_by_ctor
            .iter()
            .map(|&field| fields[field].clone())
            .collect();
        // Argument::from_usize checks dynamic counts before formatting starts.
        for (ctor, (_, value, _)) in ctors.iter().zip(&bound) {
            if *ctor == FmtCtor::Usize {
                lines.push(format!("assert {value} <= 65535u64"));
            }
        }
        for token in tokens {
            match token {
                FmtToken::Lit(piece) => {
                    if piece.is_empty() {
                        continue;
                    }
                    lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(piece)))
                }
                FmtToken::Hole { position, spec } => {
                    let at = *position as usize;
                    let (ty, text, arg) = bound.get(at).ok_or("fmt hole count")?;
                    if let Some(precision) = spec.as_ref().and_then(|s| s.precision) {
                        if ctors[at] != FmtCtor::Display
                            || !matches!(ty.kind(), ty::Float(ty::FloatTy::F64))
                        {
                            return Err("fmt precision type".into());
                        }
                        self.helper("baFmtFixed64");
                        lines.push(format!("baFmtFixed64(mut {buf}, {text}, {precision}u64)"));
                        continue;
                    }
                    // Character escape iterators write scalars directly to the formatter,
                    // ignoring width and alignment even for a single char.
                    if escaped_scalars[operands.field_by_ctor[at]] {
                        lines.push(format!("{buf}.push({text})"));
                        continue;
                    }
                    let ctor = ctors.get(at).copied().unwrap_or(FmtCtor::Display);
                    self.fmt_push_typed(
                        buf,
                        *ty,
                        text.clone(),
                        arg,
                        spec.as_ref(),
                        ctor,
                        &ctors,
                        &bound,
                        lines,
                    )?;
                }
            }
        }
        Ok(())
    }

    fn io_fmt_push_piece(buf: &str, pieces: &str, value: &str, lines: &mut Vec<String>) {
        lines.push(format!("{buf}.push({value})"));
        lines.push(format!("{pieces}.push(({value}).clone())"));
    }

    // Lower a tuple-struct operand used inside a formatting template. A
    // shared-reference field is Copy in Rust. Its Blood representation owns
    // the referent, so copying that reference is a structural snapshot; the
    // snapshot predicate excludes interior mutability, custom behavior and
    // shared recursive graphs where copying would be observable.
    fn io_fmt_operand_init(&mut self, value: &'tcx Expr<'tcx>, ty: ty::Ty<'tcx>) -> Result<String, String> {
        if let E::Call(fun, args) = value.kind
            && let E::Path(ref path) = fun.kind
            && let Res::Def(hir::def::DefKind::Ctor(..), _) = self.check.qpath_res(path, fun.hir_id)
            && let ty::Adt(def, adt_args) = ty.kind()
            && def.is_struct()
            && def.non_enum_variant().ctor_kind() == Some(hir::def::CtorKind::Fn)
            && def.non_enum_variant().fields.len() == args.len()
        {
            let constructor = self.constructor_name(value)?;
            let mut fields = Vec::new();
            for (index, (field, arg)) in def.non_enum_variant().fields.iter().zip(args).enumerate() {
                let field_ty = field.ty(self.tcx, adt_args).skip_normalization();
                let mut code = self.expr(arg)?;
                if let ty::Ref(_, inner, hir::Mutability::Not) = *field_ty.kind() {
                    if !self.program.types.snapshot_cloneable_data(inner) {
                        return Err("io fmt reference snapshot".into());
                    }
                    code = format!("({code}).clone()");
                }
                fields.push(format!("field{index}: {code}"));
            }
            return Ok(format!("{constructor} {{ {} }}", fields.join(", ")));
        }
        self.expr(value)
    }

    // Arguments passed to io::Write::write_fmt must retain the fragment
    // boundaries of core::fmt::write: the default implementation forwards
    // every write_str as one write_all, and a failing writer observes both
    // their order and their number. Scalar Display holes are rendered
    // directly; custom local implementations are interpreted recursively and
    // remain unsupported unless their fragment boundaries and freedom from
    // observable lazy effects are proven.
    pub(super) fn io_fmt_arguments(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        if !self.program.types.format_arguments(self.check.expr_ty(e)) {
            return Ok(None);
        }
        let Some((tokens, ctors, operands)) = self.fmt_parse_write(e) else {
            return Ok(None);
        };
        let literal = if ctors.is_empty()
            && tokens.iter().all(|token| matches!(token, FmtToken::Lit(_)))
        {
            Some(
                tokens
                    .iter()
                    .map(|token| match token {
                        FmtToken::Lit(text) => text.as_str(),
                        FmtToken::Hole { .. } => unreachable!(),
                    })
                    .collect::<String>(),
            )
        } else {
            None
        };
        let dynamic = literal.is_none();
        if dynamic && ctors.iter().any(|ctor| !matches!(ctor, FmtCtor::Display | FmtCtor::Usize)) {
            return Err("io fmt trait constructor".into());
        }

        let suffix = e.hir_id.local_id.as_u32();
        let text = self.unique_local(format!("baIoFmtText{suffix}"));
        let pieces = self.unique_local(format!("baIoFmtPieces{suffix}"));
        let mut lines = vec![
            format!("let {text} = \"\".clone()"),
            format!("let {pieces}: Vec<str> = []"),
        ];

        let mut fields = Vec::with_capacity(operands.values.len());
        for (index, value) in operands.values.into_iter().enumerate() {
            let ty = self.check.expr_ty_adjusted(value).peel_refs();
            let text_value = if Self::fmt_repeatable(value) {
                self.expr(value)?
            } else {
                let name = self.unique_local(format!("baIoFmtArg{index}_{suffix}"));
                let init = self.io_fmt_operand_init(value, ty)?;
                let init = if ty.is_str() {
                    format!("({init}).clone()")
                } else {
                    init
                };
                lines.push(format!("let {name}: {} = {init}", self.ty(ty)?));
                name
            };
            fields.push((ty, text_value));
        }
        let bound: Vec<_> = operands
            .field_by_ctor
            .iter()
            .map(|&field| fields.get(field).cloned().ok_or("io fmt operand field"))
            .collect::<Result<_, _>>()?;
        // Argument::from_usize rejects a count above u16::MAX before writing.
        for (ctor, (_, count)) in ctors.iter().zip(&bound) {
            if *ctor == FmtCtor::Usize {
                lines.push(format!("assert {count} <= 65535u64"));
            }
        }

        if let Some(literal) = literal {
            let escaped = format!("\"{}\"", Self::fmt_escape(&literal));
            if !literal.is_empty() {
                Self::io_fmt_push_piece(&text, &pieces, &escaped, &mut lines);
            }
            self.program.types.io_fmt_arguments_used.set(true);
            lines.push(format!(
                "BaIoFmtArguments {{ text: {text}, pieces: {pieces}, literal: Option<str>.Some({escaped}) }}"
            ));
            return Ok(Some(block(&lines)));
        }

        let mut holes = 0;
        for token in tokens {
            match token {
                FmtToken::Lit(piece) => {
                    if piece.is_empty() {
                        continue;
                    }
                    let piece = format!("\"{}\"", Self::fmt_escape(&piece));
                    Self::io_fmt_push_piece(&text, &pieces, &piece, &mut lines);
                }
                FmtToken::Hole { position, spec } => {
                    let at = position as usize;
                    if ctors.get(at) != Some(&FmtCtor::Display) {
                        return Err("io fmt trait constructor".into());
                    }
                    let (ty, value) = bound.get(at).ok_or("io fmt hole count")?;
                    if let Some(spec) = spec {
                        if !ty.is_str()
                            && !matches!(ty.kind(), ty::Adt(def, _)
                                if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
                        {
                            return Err("io fmt spec".into());
                        }
                        let width = match spec.width {
                            None => "0u64".into(),
                            Some((false, width)) => format!("{width}u64"),
                            Some((true, source)) => {
                                let source = source as usize;
                                if ctors.get(source) != Some(&FmtCtor::Usize) {
                                    return Err("io fmt width source".into());
                                }
                                bound.get(source).ok_or("io fmt width count")?.1.clone()
                            }
                        };
                        // Formatter::pad writes each fill character on its own.
                        let hole = holes;
                        holes += 1;
                        let pad = self.unique_local(format!("baIoFmtPad{hole}_{suffix}"));
                        let left = self.unique_local(format!("baIoFmtLeft{hole}_{suffix}"));
                        let step = self.unique_local(format!("baIoFmtStep{hole}_{suffix}"));
                        let before = match spec.align {
                            0 | 3 => "0u64".into(),
                            1 => pad.clone(),
                            2 => format!("{pad} / 2u64"),
                            _ => return Err("io fmt align".into()),
                        };
                        let fill = format!("std.text.from_scalar({}u32)", spec.fill);
                        lines.push(format!("let {pad}: u64 = ({width}).saturating_sub(std.text.char_count({value}))"));
                        lines.push(format!("let {left}: u64 = {before}"));
                        lines.push(format!("for {step} in 0u64..{left} {{ {text}.push({fill})\n{pieces}.push({fill}) }}"));
                        Self::io_fmt_push_piece(&text, &pieces, value, &mut lines);
                        lines.push(format!("for {step} in {left}..{pad} {{ {text}.push({fill})\n{pieces}.push({fill}) }}"));
                        continue;
                    }
                    let mut simple = true;
                    match ty.kind() {
                        _ if ty.is_str()
                            || matches!(ty.kind(), ty::Adt(def, _)
                                if self.tcx.is_lang_item(def.did(), crate::LangItem::String)) =>
                        {
                            Self::io_fmt_push_piece(&text, &pieces, value, &mut lines);
                        }
                        ty::Bool => {
                            lines.push(format!(
                                "if {value} {{ {text}.push(\"true\")\n{pieces}.push((\"true\").clone()) }} else {{ {text}.push(\"false\")\n{pieces}.push((\"false\").clone()) }}"
                            ));
                        }
                        ty::Char => {
                            let piece = self.unique_local(format!("baIoFmtPiece{at}_{suffix}"));
                            lines.push(format!("let {piece} = \"\".clone()"));
                            lines.push(format!(
                                "std.text.push_char(mut {piece}, std.text.Char({value}))"
                            ));
                            Self::io_fmt_push_piece(&text, &pieces, &piece, &mut lines);
                        }
                        ty::Uint(kind) if !matches!(kind, rustc_middle::ty::UintTy::U128) => {
                            let conv = self.fmt_int_conv(*ty, value.clone())?;
                            let piece = self.unique_local(format!("baIoFmtPiece{at}_{suffix}"));
                            lines.push(format!("let {piece} = \"\".clone()"));
                            lines.push(format!("std.text.push_u64(mut {piece}, {conv})"));
                            Self::io_fmt_push_piece(&text, &pieces, &piece, &mut lines);
                        }
                        ty::Int(kind) if !matches!(kind, rustc_middle::ty::IntTy::I128) => {
                            let conv = self.fmt_int_conv(*ty, value.clone())?;
                            let piece = self.unique_local(format!("baIoFmtPiece{at}_{suffix}"));
                            lines.push(format!("let {piece} = \"\".clone()"));
                            lines.push(format!(
                                "if {conv} < 0i64 {{ {text}.push(\"-\")\n{pieces}.push((\"-\").clone())\nstd.text.push_u64(mut {piece}, ({conv}).unsigned_abs()) }} else {{ std.text.push_i64(mut {piece}, {conv}) }}"
                            ));
                            Self::io_fmt_push_piece(&text, &pieces, &piece, &mut lines);
                        }
                        ty::Adt(def, _) if def.did().is_local() => {
                            let evaluated = self.mir_display_pieces_value(value.clone(), *ty)?;
                            let nested = self.unique_local(format!("baIoFmtCustom{at}_{suffix}"));
                            let item = self.unique_local(format!("baIoFmtCustomPiece{at}_{suffix}"));
                            lines.push(format!("let {nested} = {evaluated}"));
                            lines.push(format!("{text}.push({nested}.0)"));
                            lines.push(format!(
                                "for {item} in move {nested}.1 {{ {pieces}.push({item}) }}"
                            ));
                        }
                        ty::Param(_) | ty::Alias(..) => {
                            let display = self
                                .tcx
                                .get_diagnostic_item(rustc_span::sym::Display)
                                .ok_or("no Display")?;
                            if !self.trait_bound_proven(display, *ty) {
                                return Err("missing Display bound".into());
                            }
                            self.method_witnesses.push((
                                rustc_span::Symbol::intern("BaDisplayPieces"),
                                self.tcx.mk_args(&[(*ty).into()]),
                            ));
                            let nested = self.unique_local(format!("baIoFmtGeneric{at}_{suffix}"));
                            let item = self.unique_local(format!("baIoFmtGenericPiece{at}_{suffix}"));
                            lines.push(format!("let {nested} = BaDisplayPieces.render({value})"));
                            lines.push(format!("{text}.push({nested}.0)"));
                            lines.push(format!(
                                "for {item} in move {nested}.1 {{ {pieces}.push({item}) }}"
                            ));
                        }
                        _ => simple = false,
                    }
                    if !simple {
                        return Err("io fmt argument type".into());
                    }
                }
            }
        }
        self.program.types.io_fmt_arguments_used.set(true);
        lines.push(format!(
            "BaIoFmtArguments {{ text: {text}, pieces: {pieces}, literal: Option<str>.None }}"
        ));
        Ok(Some(block(&lines)))
    }

    // Width value emission: literals are plain constants, indirect counts
    // read the bound usize operand (already evaluated once in order).
    fn fmt_width(
        &mut self,
        spec: &FmtSpec,
        ctors: &[FmtCtor],
        bound: &[(ty::Ty<'tcx>, String, &'tcx Expr<'tcx>)],
    ) -> Result<String, String> {
        let Some((indirect, value)) = spec.width else {
            return Err("fmt width missing".into());
        };
        if !indirect {
            return Ok(format!("{value}u64"));
        }
        let at = value as usize;
        if ctors.get(at) != Some(&FmtCtor::Usize) {
            return Err("fmt width source".into());
        }
        let (_, text, _) = bound.get(at).ok_or("fmt width count")?;
        Ok(text.clone())
    }

    fn fmt_repeatable(e: &Expr<'_>) -> bool {
        match e.kind {
            E::Path(_) => true,
            E::Field(base, _) => matches!(base.kind, E::Path(_)),
            _ => false,
        }
    }

    fn fmt_repeatable_through_refs(mut e: &Expr<'_>) -> bool {
        loop {
            match e.kind {
                E::DropTemps(inner) | E::Use(inner, _) | E::AddrOf(_, _, inner) => e = inner,
                _ => return Self::fmt_repeatable(e),
            }
        }
    }

    // The Display impl of either char escape iterator is the concatenation of
    // the escaped scalar. Render that text directly; the iterator itself is a
    // lazy standard type with no observable state beyond the input char.
    fn fmt_char_escape(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let mut value = e;
        while let E::DropTemps(inner) | E::Use(inner, _) = value.kind {
            value = inner;
        }
        let E::MethodCall(_, receiver, [], _) = value.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(value.hir_id) else {
            return Ok(None);
        };
        let helper = match self.tcx.item_name(id).as_str() {
            "escape_debug" => "baCharEscapeDebug",
            "escape_default" => "baCharEscapeDefault",
            _ => return Ok(None),
        };
        if !self.inherent_char_method(id)
            || !self.check.expr_ty(receiver).peel_refs().is_char()
        {
            return Ok(None);
        }
        let input = self.expr(receiver)?;
        self.helper(helper);
        Ok(Some(format!("{helper}({input})")))
    }

    fn fmt_lower_hex_text(&mut self, ty: Ty<'tcx>, arg: &'tcx Expr<'tcx>, value: &str) -> Code {
        // LowerHex has no diagnostic item. Find the core trait, then let
        // rustc select its impl in the caller's generic environment.
        let tcx = self.tcx;
        let fmt = crate::program::lower_hex_fmt(tcx).ok_or("no local LowerHex")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, fmt, tcx.mk_args(&[ty.into()]))
            .ok()
            .flatten()
            .filter(|instance| instance.def_id().is_local())
            .ok_or("unresolved local LowerHex::fmt")?;
        let key = self.call_key(instance.def_id(), instance.args)?;
        if let Some(function) = self.program.functions.get(&key) {
            if !function.effects.mutable.is_empty() {
                return Err("fmt lower hex effect".into());
            }
        }
        self.invoke_instantiated(key, &[arg], None, Some(instance.args), Some(&[value]), None)
    }

    fn projected_intrinsic(&mut self, ty: Ty<'tcx>, op: ProjectedIntrinsic<'_>) -> Code {
        use crate::types::{projection_name, trait_name};
        let tcx = self.tcx;
        let (prefix, unsupported) = match op {
            ProjectedIntrinsic::RadixBits(_) => ("baRadixBits", "fmt non-integer radix projection"),
            ProjectedIntrinsic::SizeOf => ("baSizeOf", "size_of of a generic type"),
        };
        let ty::Alias(_, alias) = ty.kind() else {
            return Err(unsupported.into());
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return Err(unsupported.into());
        };
        let ty::Param(param) = alias.args.type_at(0).kind() else {
            return Err(unsupported.into());
        };
        let owner = tcx.parent(assoc);
        let name = format!("{prefix}_{}", tcx.item_name(assoc));
        // Each row must have a concrete Rust layout or integer bit pattern.
        // Never substitute the size of the Blood representation.
        let impls = self
            .program
            .types
            .all_trait_impls
            .get(&owner)
            .ok_or(unsupported)?;
        if !self.projected_receiver(ty)
            || alias.args.len() != 1
            || impls.is_empty()
            || impls.iter().any(|&imp| {
                let receiver = tcx.type_of(imp).instantiate_identity().skip_normalization();
                let Some(item) = crate::program::implemented_type(tcx, receiver, assoc) else {
                    return true;
                };
                match op {
                    ProjectedIntrinsic::RadixBits(_) => radix_bits(item, "arg0").is_none(),
                    ProjectedIntrinsic::SizeOf => layout_bytes(tcx, item).is_none(),
                }
            })
            || tcx
                .associated_items(owner)
                .in_definition_order()
                .any(|item| item.name().as_str() == name)
        {
            return Err(unsupported.into());
        }
        let (input, argument, arg_count) = match op {
            ProjectedIntrinsic::RadixBits(value) => (
                format!("arg0: {}", projection_name(tcx, "Self", assoc)),
                value,
                1,
            ),
            ProjectedIntrinsic::SizeOf => (String::new(), "", 0),
        };
        self.operations.push(Operation {
            owner,
            // This intrinsic belongs to the projection itself, not to a
            // method of the projected type.
            method: assoc,
            declaration: format!("fn {name}({input}) -> u64"),
            name: name.clone(),
            result: "u64".into(),
            arg_count,
            fallible: false,
            error_value: false,
            constant: matches!(op, ProjectedIntrinsic::SizeOf),
            projection: Some((assoc, alias.args)),
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        let parameter = type_param_name(param.name, param.index);
        Ok(format!(
            "{}.{name}<{parameter}>({argument})",
            trait_name(tcx, owner)
        ))
    }

    fn fmt_float_call(&mut self, buf: &str, ty: Ty<'tcx>, value: &str, marker: &str) -> Code {
        let helper = match ty.kind() {
            ty::Float(ty::FloatTy::F64) => "baFmtFloat",
            ty::Float(ty::FloatTy::F32) => "baFmtFloat32",
            _ => return Err("fmt exponential type or spec".into()),
        };
        self.helper(helper);
        Ok(format!("{helper}(mut {buf}, {value}, {marker:?})"))
    }

    // The pinned core formatters read only the stored error kind. The
    // parser's Option shortcut discards that kind, so this path requires
    // an actual error value, with every variant represented in Blood.
    fn fmt_parse_error_arms(&self, ty: Ty<'tcx>, ctor: FmtCtor) -> Option<String> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        let tcx = self.tcx;
        if def.did().krate != tcx.get_diagnostic_item(sym::Debug)?.krate || !def.is_struct() {
            return None;
        }
        let messages: &[(&str, &str)] = match tcx.def_path_str(def.did()).as_str() {
            "std::num::ParseIntError" | "core::num::ParseIntError" => &[
                ("Empty", "cannot parse integer from empty string"),
                ("InvalidDigit", "invalid digit found in string"),
                ("PosOverflow", "number too large to fit in target type"),
                ("NegOverflow", "number too small to fit in target type"),
                ("Zero", "number would be zero for non-zero type"),
                ("NotAPowerOfTwo", "number is not a power of two"),
            ],
            "std::num::ParseFloatError" | "core::num::ParseFloatError" => &[
                ("Empty", "cannot parse float from empty string"),
                ("Invalid", "invalid float literal"),
            ],
            _ => return None,
        };
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let kind = field.ty(tcx, args).skip_normalization().ty_adt_def()?;
        if field.name.as_str() != "kind" || !kind.is_enum() || kind.variants().len() != messages.len() {
            return None;
        }
        let mut arms = Vec::new();
        for variant in kind.variants() {
            if !variant.fields.is_empty() {
                return None;
            }
            let (name, text) = messages.iter().find(|(name, _)| *name == variant.name.as_str())?;
            let message = match ctor {
                FmtCtor::Display => text.to_string(),
                FmtCtor::Debug => format!("{} {{ kind: {name} }}", tcx.item_name(def.did())),
                _ => return None,
            };
            arms.push(format!(".{name} => \"{message}\""));
        }
        Some(arms.join(", "))
    }

    fn float_tuple(ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Tuple(fields) if fields.len() >= 2
            && fields.iter().all(|f| matches!(f.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64))))
    }

    // Alternate Debug uses four spaces per nesting level and a trailing
    // comma for every element, including the last field of each tuple.
    fn pretty_float_debug(
        &mut self,
        buf: &str,
        ty: Ty<'tcx>,
        value: &str,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if ty.is_floating_point() {
            lines.push(self.fmt_float_call(buf, ty, value, "?")?);
            return Ok(());
        }
        let item = self.program.types.vec_element(ty)
            .filter(|&t| Self::float_tuple(t))
            .ok_or("fmt alternate debug type")?;
        let ty::Tuple(fields) = *item.kind() else { unreachable!() };
        let at = self.unique_local("baFmtIndex".into());
        let mut row = vec![format!(r#"{buf}.push("    (\n")"#)];
        for (index, field) in fields.iter().enumerate() {
            row.push(format!(r#"{buf}.push("        ")"#));
            row.push(self.fmt_float_call(buf, field, &format!("{value}[{at}].{index}"), "?")?);
            row.push(format!(r#"{buf}.push(",\n")"#));
        }
        row.push(format!(r#"{buf}.push("    ),\n")"#));
        lines.push(format!(r#"{buf}.push("[")"#));
        lines.push(format!(r#"if {value}.len() > 0 {{ {buf}.push("\n") }}"#));
        lines.push(format!("for {at} in 0u64..{value}.len() {}", block(&row)));
        lines.push(format!(r#"{buf}.push("]")"#));
        Ok(())
    }

    fn fmt_push_typed(
        &mut self,
        buf: &str,
        ty: ty::Ty<'tcx>,
        value: String,
        arg: &'tcx Expr<'tcx>,
        spec: Option<&FmtSpec>,
        ctor: FmtCtor,
        ctors: &[FmtCtor],
        bound: &[(ty::Ty<'tcx>, String, &'tcx Expr<'tcx>)],
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if let Some(spec) = spec
            && spec.alternate && spec.debug_hex_upper.is_none()
        {
            if ctor != FmtCtor::Debug || spec.width.is_some() || spec.sign_plus || spec.zero_pad {
                return Err("fmt alternate debug spec".into());
            }
            return self.pretty_float_debug(buf, ty, &value, lines);
        }
        if matches!(ctor, FmtCtor::LowerExp | FmtCtor::UpperExp)
            || (matches!(ctor, FmtCtor::Display | FmtCtor::Debug)
                && spec.is_none()
                && matches!(ty.kind(), ty::Float(..)))
        {
            if spec.is_some() {
                return Err("fmt exponential type or spec".into());
            }
            let marker = match ctor {
                FmtCtor::LowerExp => "e",
                FmtCtor::UpperExp => "E",
                FmtCtor::Debug => "?",
                _ => "",
            };
            lines.push(self.fmt_float_call(buf, ty, &value, marker)?);
            return Ok(());
        }
        let radix = match ctor {
            FmtCtor::Debug => {
                let hex = spec.and_then(|s| s.debug_hex_upper);
                if hex.is_some() && radix_bits(ty, &value).is_none() {
                    // The standard list formatter passes the same width and
                    // radix to each element. Alternate lists use indentation.
                    let element = self.fmt_debug_sequence_element(ty)
                        .filter(|&element| radix_bits(element, "").is_some())
                        .ok_or("fmt debug hex type")?;
                    if spec.is_some_and(|s| s.alternate) {
                        return Err("fmt alternate debug sequence".into());
                    }
                    let at = self.unique_local("baFmtSeqAt".into());
                    let mut inner = Vec::new();
                    self.fmt_push_typed(
                        buf, element, format!("{value}[{at}]"), arg, spec, ctor, ctors, bound,
                        &mut inner,
                    )?;
                    lines.push(debug_sequence(buf, &value, &at, &inner.join("\n")));
                    return Ok(());
                }
                hex.map(|upper| (16, upper))
            }
            FmtCtor::Binary => Some((2, false)),
            FmtCtor::Octal => Some((8, false)),
            FmtCtor::LowerHex => Some((16, false)),
            FmtCtor::UpperHex => Some((16, true)),
            _ => None,
        };
        if let Some((radix, upper)) = radix {
            // Rust prints binary/octal/hex of a signed integer as the digits
            // of its two's complement bit pattern, without any sign: exactly
            // the unsigned widening of the same-width bit cast.
            if spec.is_some_and(|spec| !spec.zero_pad || spec.sign_plus) {
                return Err("fmt radix spec".into());
            }
            if ctor == FmtCtor::LowerHex && matches!(ty.kind(), ty::Adt(..)) {
                if spec.is_some() {
                    return Err("fmt radix spec".into());
                }
                let text = self.fmt_lower_hex_text(ty, arg, &value)?;
                lines.push(format!("{buf}.push({text})"));
                return Ok(());
            }
            let conv = match radix_bits(ty, &value) {
                Some(bits) => bits,
                None => self.projected_intrinsic(ty, ProjectedIntrinsic::RadixBits(&value))?,
            };
            self.program.types.fmt_radix_used.set(true);
            if let Some(spec) = spec {
                let mut width = self.fmt_width(spec, ctors, bound)?;
                // The lower-case prefix precedes padding even for upper hex.
                // The minimum field width includes both prefix characters.
                if spec.alternate {
                    lines.push(format!("{buf}.push(\"0x\")"));
                    width = format!("(if {width} > 2u64 {{ {width} - 2u64 }} else {{ 0u64 }})");
                }
                let digits =
                    self.unique_local(format!("baFmtDigits{}", arg.hir_id.local_id.as_u32()));
                lines.push(format!("let {digits} = \"\".clone()"));
                lines.push(format!(
                    "baFmtRadix(mut {digits}, {conv}, {radix}u64, {upper})"
                ));
                // Radix digits are ASCII. Width is a minimum, even for negative
                // integers whose full two's complement pattern must be printed.
                lines.push(format!(
                    "if {width} > {digits}.len() {{ std.text.push_pad_start(mut {buf}, {digits}, {width}, std.text.Char(48u32)) }} else {{ {buf}.push({digits}) }}"
                ));
            } else {
                lines.push(format!(
                    "baFmtRadix(mut {buf}, {conv}, {radix}u64, {upper})"
                ));
            }
            return Ok(());
        }
        if self.program.types.format_arguments(ty)
            && matches!(ctor, FmtCtor::Display | FmtCtor::Debug)
        {
            // Display for fmt::Arguments writes its already formatted pieces;
            // formatter width/alignment on the Arguments object itself is not
            // a padding operation over the whole message. Debug uses the same
            // message text for this type.
            return self.fmt_debug_push_typed(buf, ty, value, lines);
        }
        let debug = ctor == FmtCtor::Debug;
        if let Some(spec) = spec {
            return self.fmt_push_spec(buf, ty, value, arg, spec, debug, ctors, bound, lines);
        }
        if let Some(arms) = self.fmt_parse_error_arms(ty, ctor) {
            lines.push(format!("{buf}.push(match ({value}).kind {{ {arms} }})"));
            return Ok(());
        }
        // NonZero's default Display and Debug both delegate to the integer
        // already used as its Blood representation.
        let ty = crate::types::nonzero_primitive(self.tcx, ty).unwrap_or(ty);
        if ctor == FmtCtor::Debug && crate::types::any_error(self.tcx, ty) {
            self.helper("baAnyErrorDebug");
            lines.push(format!("{buf}.push(baAnyErrorDebug({value}))"));
            return Ok(());
        }
        if ctor == FmtCtor::Display {
            if crate::types::any_error(self.tcx, ty) {
                lines.push(format!("{buf}.push(({value}).chain[0])"));
                return Ok(());
            }
            if ty.ty_adt_def().is_some_and(|def| crate::types::is_io_error(self.tcx, def.did())) {
                lines.push(format!("{buf}.push(({value}).message.clone())"));
                return Ok(());
            }
            if crate::types::cow_str(self.tcx, ty) {
                lines.push(format!("{buf}.push(baCowStrRead(({value}).clone()))"));
                return Ok(());
            }
        }
        if debug {
            // Debug text for integers and bool is the Display text, byte for
            // byte. Strings and chars quote and escape exactly.
            if ty.is_str()
                || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            {
                self.helper("baFmtDebugText");
                lines.push(format!("{buf}.push(baFmtDebugText({value}, true))"));
                return Ok(());
            }
            if matches!(ty.kind(), ty::Char) {
                self.helper("baFmtDebugText");
                lines.push(format!(
                    "{buf}.push(baFmtDebugText(std.text.from_scalar({value}), false))"
                ));
                return Ok(());
            }
        }
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            lines.push(format!("{buf}.push({value})"));
            return Ok(());
        }
        if ty.is_bool() {
            lines.push(format!(
                "if {value} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }}"
            ));
            return Ok(());
        }
        match ty.kind() {
            ty::Uint(k) if !matches!(k, rustc_middle::ty::UintTy::U128) => {
                let conv = if matches!(
                    *k,
                    rustc_middle::ty::UintTy::U64 | rustc_middle::ty::UintTy::Usize
                ) {
                    value
                } else {
                    format!("({value}).to_u64()")
                };
                lines.push(format!("std.text.push_u64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Int(k) if !matches!(k, rustc_middle::ty::IntTy::I128) => {
                let conv = if matches!(
                    *k,
                    rustc_middle::ty::IntTy::I64 | rustc_middle::ty::IntTy::Isize
                ) {
                    value
                } else {
                    format!("({value}).to_i64()")
                };
                lines.push(format!("std.text.push_i64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Char if !debug => {
                lines.push(format!(
                    "std.text.push_char(mut {buf}, std.text.Char({value}))"
                ));
                Ok(())
            }
            ty::Adt(..) if ctor == FmtCtor::Display && self.program.types.opaque_error_box(ty) => {
                let carrier = self.program.types.opaque_error_carrier();
                let text = self.fmt_service("BaOpaqueErrorDisplay", carrier, &value)?;
                lines.push(format!("{buf}.push({text})"));
                Ok(())
            }
            ty::Param(_) | ty::Alias(..) if ctor == FmtCtor::Display => {
                let display = self.tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
                if !self.trait_bound_proven(display, ty) {
                    return Err("missing Display bound".into());
                }
                self.method_witnesses.push((
                    rustc_span::Symbol::intern("BaDisplayText"),
                    self.tcx.mk_args(&[ty.into()]),
                ));
                lines.push(format!("{buf}.push(BaDisplayText.render({value}))"));
                Ok(())
            }
            ty::Adt(..) if !debug => {
                // A local type with a translated Display: the format hole
                // produces exactly its Display text.
                let text = self.fmt_display_text(arg, value)?;
                lines.push(format!("{buf}.push({text})"));
                Ok(())
            }
            ty::Adt(def, _)
                if debug && self.tcx.is_lang_item(def.did(), crate::LangItem::Option) =>
            {
                // Option prints through its structure: Some(x) or None.
                self.fmt_debug_push_typed(buf, ty, value, lines)
            }
            ty::Adt(..) if debug && result_parts(self.tcx, ty).is_some() => {
                self.fmt_debug_push_typed(buf, ty, value, lines)
            }
            ty::Param(_) | ty::Alias(..) | ty::Tuple(..) if debug => {
                self.fmt_debug_push_typed(buf, ty, value, lines)
            }
            ty::Slice(_) | ty::Array(..) if debug => self.fmt_debug_push_typed(buf, ty, value, lines),
            ty::Adt(..) if debug && self.program.types.tree_map(ty) => {
                self.fmt_debug_push_typed(buf, ty, value, lines)
            }
            ty::Adt(..) if debug => {
                if self.fmt_debug_sequence_element(ty).is_some()
                    || self.program.types.vec_into_iter(ty)
                    || self.unix_debug_path(ty)
                    || self.program.types.slice_iter_element(ty).is_some()
                    || self.program.types.mutable_slice_iter_element(ty).is_some()
                    || self.program.types.integer_range(ty)
                    || self.program.types.shared_text(ty)
                {
                    return self.fmt_debug_push_typed(buf, ty, value, lines);
                }
                if self.fmt_debug_push_derived_struct(buf, ty, value.clone(), lines)? {
                    return Ok(());
                }
                // Use the bound value: invoking Debug on the original
                // expression would evaluate a constructor a second time.
                let text = if Self::fmt_repeatable(arg) {
                    self.fmt_debug_text(arg)?
                } else {
                    self.fmt_debug_invoke(ty, value)?
                };
                lines.push(format!("{buf}.push({text})"));
                Ok(())
            }
            _ => Err("fmt argument type".into()),
        }
    }

    // Render a hole carrying a format spec. The content is materialized into
    // a temporary string and then padded, which matches Rust byte for byte:
    // fill padding treats the sign as part of the text, widths count chars,
    // and content longer than the width is never truncated. Zero padding
    // handles the sign separately, before the first digit.
    fn fmt_push_spec(
        &mut self,
        buf: &str,
        ty: ty::Ty<'tcx>,
        value: String,
        arg: &'tcx Expr<'tcx>,
        spec: &FmtSpec,
        debug: bool,
        ctors: &[FmtCtor],
        bound: &[(ty::Ty<'tcx>, String, &'tcx Expr<'tcx>)],
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if debug {
            return Err("fmt debug spec".into());
        }
        let numeric = matches!(ty.kind(), ty::Uint(..) | ty::Int(..))
            && !matches!(
                ty.kind(),
                ty::Uint(rustc_middle::ty::UintTy::U128) | ty::Int(rustc_middle::ty::IntTy::I128)
            );
        let text_kind = ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            || matches!(ty.kind(), ty::Bool | ty::Char);
        let display_adt = !numeric && !text_kind && matches!(ty.kind(), ty::Adt(..));
        if !numeric && !text_kind && !display_adt {
            return Err("fmt spec type".into());
        }
        let mut pad_impl = false;
        if display_adt {
            // Width, fill and alignment ride on the Formatter object; an
            // implementation writing through write!/write_str never pads.
            // pad ignores the sign, so without a width its text is plain; a
            // forward to an integer would print the sign and stays TODO. Anything else — padding,
            // forwarding, unknown uses — stays TODO, except a whole-body
            // pad implementation, where the spec pads exactly that text.
            if spec.width.is_none() && !spec.sign_plus
                || self.fmt_spec_ignored(arg)?
                || spec.width.is_none() && self.fmt_pure_pad(arg)?
            {
                let text = self.fmt_display_text(arg, value)?;
                lines.push(format!("{buf}.push({text})"));
                return Ok(());
            }
            if spec.zero_pad || spec.sign_plus {
                return Err("fmt spec adt".into());
            }
            if !self.fmt_pure_pad(arg)? {
                return Err("fmt spec adt".into());
            }
            pad_impl = true;
        }
        if spec.sign_plus && !numeric {
            return Err("fmt sign type".into());
        }
        let signed = matches!(ty.kind(), ty::Int(..));
        // core::fmt::Display for str, String, bool and char delegates to
        // Formatter::pad; unlike pad_integral that path never consults the
        // sign-aware zero-padding flag. The flag is therefore inert for
        // these primitive text values, but remains observable for a custom
        // ADT Display implementation.
        let primitive_text = text_kind;
        if spec.zero_pad && !numeric && !primitive_text {
            return Err("fmt zero type".into());
        }
        let zero_pad = spec.zero_pad && numeric;
        // Center alignment distributes the padding with the odd unit on the
        // right; emit it by hand.
        let width = if spec.width.is_some() {
            Some(self.fmt_width(spec, ctors, bound)?)
        } else {
            None
        };
        let fill = format!(
            "std.text.Char({}u32)",
            if zero_pad { 48 } else { spec.fill }
        );

        // The zero flag overrides fill and alignment. A sign consumes one
        // column if present, even when the requested width is zero.
        if zero_pad {
            let width = width.ok_or("fmt zero width")?;
            let conv = self.fmt_int_conv(ty, value)?;
            let negative = format!("({conv}) < 0i64");
            let magnitude = if signed {
                let positive = if spec.sign_plus {
                    format!(" else {{ {buf}.push(\"+\") }}")
                } else {
                    String::new()
                };
                lines.push(format!("if {negative} {{ {buf}.push(\"-\") }}{positive}"));
                // The magnitude of i64::MIN only fits in an unsigned type.
                format!("({conv}).unsigned_abs()")
            } else {
                conv
            };
            if spec.sign_plus && !signed {
                lines.push(format!("{buf}.push(\"+\")"));
            }
            let digits = if spec.sign_plus {
                format!("if {width} > 0u64 {{ {width} - 1u64 }} else {{ 0u64 }}")
            } else if signed {
                format!("if {negative} && {width} > 0u64 {{ {width} - 1u64 }} else {{ {width} }}")
            } else {
                width
            };
            lines.push(format!(
                "std.text.push_u64_pad_start(mut {buf}, {magnitude}, {digits}, {fill})"
            ));
            return Ok(());
        }

        // Materialize the content.
        let part = self.unique_local(format!("baFmtPart{}", arg.hir_id.local_id.as_u32()));
        lines.push(format!("let {part} = \"\".clone()"));
        if numeric {
            if spec.sign_plus {
                let positive = if signed {
                    format!("if {value} >= 0 {{ {part}.push(\"+\") }}")
                } else {
                    format!("{part}.push(\"+\")")
                };
                lines.push(positive);
            }
            let conv = self.fmt_int_conv(ty, value.clone())?;
            let push = if signed { "push_i64" } else { "push_u64" };
            lines.push(format!("std.text.{push}(mut {part}, {conv})"));
        } else if matches!(ty.kind(), ty::Bool) {
            lines.push(format!(
                "if {value} {{ {part}.push(\"true\") }} else {{ {part}.push(\"false\") }}"
            ));
        } else if matches!(ty.kind(), ty::Char) {
            lines.push(format!(
                "std.text.push_char(mut {part}, std.text.Char({value}))"
            ));
        } else if display_adt {
            if !pad_impl {
                return Err("fmt spec adt".into());
            }
            // A whole-body pad implementation pads its own text: the spec
            // applies to exactly these bytes.
            let text = self.fmt_display_text(arg, value)?;
            lines.push(format!("{part}.push({text})"));
        } else {
            lines.push(format!("{part}.push({value})"));
        }

        let Some(width) = width else {
            lines.push(format!("{buf}.push({part})"));
            return Ok(());
        };
        // Alignment: the default is right for numbers, left for text. Zero
        // padding reaches here only for unsigned integers with an explicit
        // alignment, where fill wins over the zero flag.
        let align = if spec.align == 3 {
            if numeric { 1 } else { 0 }
        } else {
            spec.align
        };
        let count = self.unique_local(format!("baFmtCount{}", arg.hir_id.local_id.as_u32()));
        let pad = self.unique_local(format!("baFmtPad{}", arg.hir_id.local_id.as_u32()));
        match align {
            1 => {
                lines.push(format!(
                    "{{ let {count} = std.text.char_count({part}); if {width} > {count} {{ std.text.push_pad_start(mut {buf}, {part}, {width}, {fill}) }} else {{ {buf}.push({part}) }} }}"
                ));
            }
            0 => {
                lines.push(format!(
                    "{{ let {count} = std.text.char_count({part}); if {width} > {count} {{ std.text.push_pad_end(mut {buf}, {part}, {width}, {fill}) }} else {{ {buf}.push({part}) }} }}"
                ));
            }
            2 => {
                let left = self.unique_local(format!("baFmtLeft{}", arg.hir_id.local_id.as_u32()));
                let fillstr = format!("std.text.from_scalar({}u32)", spec.fill);
                lines.push(format!(
                    "{{ let {count} = std.text.char_count({part}); if {width} > {count} {{ let {pad} = {width} - {count}; let {left} = {pad} / 2u64; {buf}.push(std.text.repeat({fillstr}, {left})); {buf}.push({part}); {buf}.push(std.text.repeat({fillstr}, {pad} - {left})) }} else {{ {buf}.push({part}) }} }}"
                ));
            }
            _ => return Err("fmt align".into()),
        }
        Ok(())
    }

    fn fmt_int_conv(&self, ty: ty::Ty<'tcx>, value: String) -> Result<String, String> {
        match ty.kind() {
            ty::Uint(k) if !matches!(k, rustc_middle::ty::UintTy::U128) => Ok(
                if matches!(
                    *k,
                    rustc_middle::ty::UintTy::U64 | rustc_middle::ty::UintTy::Usize
                ) {
                    value
                } else {
                    format!("({value}).to_u64()")
                },
            ),
            ty::Int(k) if !matches!(k, rustc_middle::ty::IntTy::I128) => Ok(
                if matches!(
                    *k,
                    rustc_middle::ty::IntTy::I64 | rustc_middle::ty::IntTy::Isize
                ) {
                    value
                } else {
                    format!("({value}).to_i64()")
                },
            ),
            _ => Err("fmt int type".into()),
        }
    }

    fn fmt_debug_sequence_element(&self, ty: ty::Ty<'tcx>) -> Option<ty::Ty<'tcx>> {
        match ty.kind() {
            ty::Slice(element) | ty::Array(element, _) => Some(*element),
            ty::Adt(def, args)
                if (self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    || self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                    || self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did()))
                    && self.program.types.global_allocator(args) =>
            {
                Some(args.type_at(0))
            }
            // Box<T> Debug forwards to T. For a boxed slice the structural
            // representation is the same immutable sequence as Vec<T>.
            ty::Adt(def, args)
                if def.is_box()
                    && self.program.types.global_allocator(args)
                    && let ty::Slice(element) = args.type_at(0).kind() =>
            {
                Some(*element)
            }
            _ => None,
        }
    }

    // The Debug witness takes a read-only view and returns independent text.
    // Structural formatting may instead destructure its input and needs an
    // unobservable copy of each element.
    fn fmt_debug_push_sequence(
        &mut self,
        buf: &str,
        element: ty::Ty<'tcx>,
        value: String,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        // A local record's Debug body receives a shared view. Resolve the
        // implementation below and pass the indexed place directly, even
        // when the record contains an iterator with an observable Clone.
        let by_view = matches!(element.kind(), ty::Param(_) | ty::Alias(..))
            || self.program.types.vec_into_iter(element)
            || matches!(element.kind(), ty::Adt(def, _) if def.is_struct() && def.did().is_local());
        if !by_view
            && (!element.is_freeze(self.tcx, env)
                || !self.program.types.cloneable_data(element)
                || self.handwritten_clone(element))
        {
            return Err("fmt debug sequence element".into());
        }
        // A symbolic array uses Vec storage. Formatting a nested row can
        // borrow it directly because the recursive sequence formatter only
        // indexes it and reads its length. Keep other containers conservative.
        let array_row = matches!(element.kind(), ty::Array(..));
        if !array_row && element.walk().any(|arg| {
            arg.as_type().is_some_and(|ty| {
                matches!(ty.kind(), ty::Array(_, size) if matches!(size.kind(), ty::ConstKind::Param(_)))
            })
        }) {
            return Err("nested symbolic array debug".into());
        }
        let at = self.unique_local("baFmtSeqAt".into());
        let mut inner = Vec::new();
        let mut item = format!("{value}[{at}]");
        if !by_view && !array_row {
            item.push_str(".clone()");
        }
        // The element expression still refers to this cursor inside nested
        // formatters. Reserve its name until the recursive expansion finishes.
        self.local_names.borrow_mut().used.insert(at.clone());
        let result = self.fmt_debug_push_typed(buf, element, item, &mut inner);
        self.local_names.borrow_mut().used.remove(&at);
        result?;
        lines.push(debug_sequence(buf, &value, &at, &inner.join("\n")));
        Ok(())
    }

    // Both UFCS and method syntax forward to the same formatter. Only
    // expand standard receivers whose Rust Debug representation we model.
    fn fmt_debug_forward(&mut self, buf: &str, receiver: &'tcx Expr<'tcx>) -> Code {
        let ty = self.check.expr_ty_adjusted(receiver).peel_refs();
        if !matches!(ty.kind(), ty::Bool | ty::Char | ty::Str | ty::Int(_) | ty::Uint(_))
            && !matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            && !self.program.types.tree_map(ty)
            && !self.program.types.integer_range(ty)
            && !self.program.types.vec_into_iter(ty)
            && self.program.types.sequence_cursor_item(ty).is_none()
            && self.fmt_debug_sequence_element(ty).is_none()
        {
            return Err("fmt forward".into());
        }
        let mut lines = Vec::new();
        self.fmt_debug_push(buf, receiver, &mut lines)?;
        Ok(block(&lines))
    }

    fn unix_debug_path(&self, ty: Ty<'tcx>) -> bool {
        ty.ty_adt_def().is_some_and(|def| {
            crate::types::is_std_path(self.tcx, def.did())
                || crate::types::is_std_path_buf(self.tcx, def.did())
        }) && self.tcx.sess.target.options.families.iter().any(|family| family == "unix")
    }

    fn fmt_debug_push(
        &mut self,
        buf: &str,
        arg: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // The field() chain coerces values to &dyn Debug; the unadjusted
        // type is the concrete one, whose implementation the dynamic
        // dispatch selects anyway.
        let ty = self.check.expr_ty(arg).peel_refs();
        let ty = crate::types::nonzero_primitive(self.tcx, ty).unwrap_or(ty);
        if let ty::Adt(def, args) = *ty.kind()
            && def.is_phantom_data()
            && self.builtin_debug_field(arg, def.did())
            && let Some(name) = self.fmt_type_name(args.type_at(0))?
        {
            lines.push(format!(r#"{buf}.push("PhantomData<")"#));
            lines.push(format!("{buf}.push({name})"));
            lines.push(format!(r#"{buf}.push(">")"#));
            return Ok(());
        }
        if let Some((key, value)) = self.debug_key_table(arg) {
            return self.fmt_debug_key_table(buf, arg, key, value, lines);
        }
        if let ty::Adt(def, args) = *ty.kind()
            && (self.tcx.is_diagnostic_item(sym::Cell, def.did())
                || self.tcx.is_diagnostic_item(sym::RefCell, def.did()))
        {
            return self.fmt_debug_cell(buf, arg, ty, def.did(), args.type_at(0), lines);
        }
        if self.key.is_original() && self.program.functions[&self.key].erased_borrows
            && let E::Field(base, _) = arg.kind
            && let Some(inner) = RcOwner::debug_payload(&self.program.types, self.id, self.check.expr_ty(base))
        {
            return self.rc_debug_field(buf, inner, lines);
        }
        if ty.ty_adt_def().is_some_and(|def| crate::types::is_chunks_exact_mut(self.tcx, def.did())) {
            return self.fmt_debug_mutable_chunks(buf, arg, ty, lines);
        }
        if let Some(arms) = self.fmt_parse_error_arms(ty, FmtCtor::Debug) {
            let value = self.expr(arg)?;
            lines.push(format!("{buf}.push(match ({value}).kind {{ {arms} }})"));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Param(_) | ty::Alias(..) | ty::Float(_))
            || self.program.types.boxed_value(ty).is_some()
            || self.program.types.opaque_error_box(ty)
            || self.program.types.format_arguments(ty)
            || self.unix_debug_path(ty)
            || self.program.types.slice_iter_element(ty).is_some()
            || self.program.types.mutable_slice_iter_element(ty).is_some()
            || self.program.types.integer_range(ty)
            || self.program.types.shared_text(ty)
        {
            let text = self.expr(arg)?;
            return self.fmt_debug_push_typed(buf, ty, text, lines);
        }
        if self.program.types.tree_map(ty)
            || self.program.types.vec_into_iter(ty)
            || self.program.types.sequence_cursor_item(ty).is_some()
            || self.fmt_debug_sequence_element(ty).is_some()
        {
            let text = self.expr(arg)?;
            let value = if Self::fmt_repeatable(arg) {
                text
            } else {
                let bind = self.unique_local(format!("baFmtSeq{}", arg.hir_id.local_id.as_u32()));
                lines.push(format!("let {bind} = {text}"));
                bind
            };
            return self.fmt_debug_push_typed(buf, ty, value, lines);
        }
        if matches!(ty.kind(), ty::Adt(..))
            && self.fmt_debug_derived_struct_shape(ty).is_some()
        {
            let mut text = self.expr(arg)?;
            if self.debug_adapter_view(ty)
                && !Self::fmt_repeatable_through_refs(arg)
            {
                let bind = self.unique_local(format!("baFmtAdapter{}", arg.hir_id.local_id.as_u32()));
                lines.push(format!("let {bind} = {text}"));
                text = bind;
            }
            return self
                .fmt_debug_push_derived_struct(buf, ty, text, lines)
                .map(|_| ());
        }
        // Option and tuple values destructure into runtime bindings, so the
        // recursion below is type-driven; the other cases lower the operand
        // expression once and recurse the same way.
        if let ty::Adt(def, args) = ty.kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
        {
            let text = self.expr(arg)?;
            let inner_ty = args.type_at(0);
            let bind = self.unique_local(format!("baFmtOpt{}", arg.hir_id.local_id.as_u32()));
            let mut inner: Vec<String> = Vec::new();
            self.fmt_debug_push_typed(buf, inner_ty, bind.clone(), &mut inner)?;
            let body = inner.join("; ");
            lines.push(format!(
                "{{ match {text} {{ .Some({bind}) => {{ {buf}.push(\"Some(\"); {body}; {buf}.push(\")\") }}, .None => {{ {buf}.push(\"None\") }} }} }}"
            ));
            return Ok(());
        }
        if let Some((ok_ty, err_ty)) = result_parts(self.tcx, ty) {
            let text = self.expr(arg)?;
            let ok_bind = self.unique_local(format!("baFmtResOk{}", arg.hir_id.local_id.as_u32()));
            let err_bind = self.unique_local(format!("baFmtResErr{}", arg.hir_id.local_id.as_u32()));
            let mut ok_lines = Vec::new();
            let mut err_lines = Vec::new();
            self.fmt_debug_push_typed(buf, ok_ty, ok_bind.clone(), &mut ok_lines)?;
            self.fmt_debug_push_typed(buf, err_ty, err_bind.clone(), &mut err_lines)?;
            let ok_body = ok_lines.join("; ");
            let err_body = err_lines.join("; ");
            lines.push(format!(
                "{{ match {text} {{ .Ok({ok_bind}) => {{ {buf}.push(\"Ok(\"); {ok_body}; {buf}.push(\")\") }}, .Err({err_bind}) => {{ {buf}.push(\"Err(\"); {err_body}; {buf}.push(\")\") }} }} }}"
            ));
            return Ok(());
        }
        if let ty::Tuple(elements) = ty.kind() {
            if elements.is_empty() {
                lines.push(format!("{buf}.push(\"()\")"));
                return Ok(());
            }
            let text = self.expr(arg)?;
            let names: Vec<String> = (0..elements.len())
                .map(|index| {
                    self.unique_local(format!("baFmtTup{index}_{}", arg.hir_id.local_id.as_u32()))
                })
                .collect();
            lines.push(format!("let ({}) = {text}", names.join(", ")));
            lines.push(format!("{buf}.push(\"(\")"));
            for (index, (element, name)) in elements.iter().zip(names.iter()).enumerate() {
                if index > 0 {
                    lines.push(format!("{buf}.push(\", \")"));
                }
                self.fmt_debug_push_typed(buf, element, name.clone(), lines)?;
            }
            if elements.len() == 1 {
                // A one-tuple prints with a trailing comma.
                lines.push(format!("{buf}.push(\",\")"));
            }
            lines.push(format!("{buf}.push(\")\")"));
            return Ok(());
        }
        if ty.is_bool() {
            let text = self.expr(arg)?;
            lines.push(format!(
                "if {text} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }}"
            ));
            return Ok(());
        }
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            let text = self.expr(arg)?;
            self.helper("baFmtDebugText");
            lines.push(format!("{buf}.push(baFmtDebugText({text}, true))"));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Char) {
            let text = self.expr(arg)?;
            self.helper("baFmtDebugText");
            lines.push(format!(
                "{buf}.push(baFmtDebugText(std.text.from_scalar({text}), false))"
            ));
            return Ok(());
        }
        match ty.kind() {
            ty::Uint(..) | ty::Int(..)
                if !matches!(
                    ty.kind(),
                    ty::Uint(rustc_middle::ty::UintTy::U128)
                        | ty::Int(rustc_middle::ty::IntTy::I128)
                ) =>
            {
                let text = self.expr(arg)?;
                let type_name = self.ty(ty)?;
                let text = self.scalar_atom(arg, &text, &type_name).unwrap_or(text);
                let conv = self.fmt_int_conv(ty, text)?;
                let push = if matches!(ty.kind(), ty::Int(..)) {
                    "push_i64"
                } else {
                    "push_u64"
                };
                lines.push(format!("std.text.{push}(mut {buf}, {conv})"));
                return Ok(());
            }
            ty::Adt(..) => {
                if self.expr_local(arg).is_some_and(|key| self.debug_tuple_binding(key))
                    && let Some((target, args)) = self.local_derived_debug(ty)
                {
                    let key = self.call_key(target, args)?;
                    let value = self.expr(arg)?;
                    let text = self.fmt_debug_call(key, value)?;
                    lines.push(format!("{buf}.push({text})"));
                    return Ok(());
                }
                // A reference coerced to &dyn Debug still dispatches to the
                // concrete field implementation. Resolve only that unsizing,
                // not a user-defined dereference or an existing trait object.
                if let Some(principal) = crate::types::dynamic(self.check.expr_ty_adjusted(arg))
                    && self.tcx.is_diagnostic_item(sym::Debug, principal)
                    && self.check.expr_ty(arg).is_ref()
                    && self.check.expr_adjustments(arg).iter().all(|adj| {
                        matches!(
                            adj.kind,
                            Adjust::Deref(DerefAdjustKind::Builtin)
                                | Adjust::Borrow(ty::adjustment::AutoBorrow::Ref(..))
                                | Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
                        )
                    })
                {
                    let value = self.expr(arg)?;
                    let text = self.fmt_debug_invoke(ty, value)?;
                    lines.push(format!("{buf}.push({text})"));
                    return Ok(());
                }
                let text = self.fmt_debug_text(arg)?;
                lines.push(format!("{buf}.push({text})"));
                return Ok(());
            }
            _ => Err("fmt debug value".into()),
        }
    }

    fn require_format_service(&mut self, service: &str, method: String) -> Result<(), String> {
        if !service.is_ascii() || service.len() > 128 || self.unique_local(service.into()) != service {
            return Err("format service name".into());
        }
        // Concatenating a type and a method name can produce the same
        // identifier for two receivers. Never overwrite the first contract.
        let declaration = format!("pub service {service} {{\n    {method}\n}}");
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        if declarations.get(service).is_some_and(|existing| *existing != declaration) {
            return Err("format service name collision".into());
        }
        declarations.insert(service.into(), declaration);
        self.effects.needs.insert(service.into());
        Ok(())
    }

    // Borrow the carrier once per occurrence. The host dispatches to
    // the original Display or Debug implementation, including its effects.
    fn fmt_service(&mut self, service: &str, carrier: &str, value: &str) -> Code {
        self.require_format_service(service, format!("fn render(value: {carrier}) -> str;"))?;
        Ok(format!("{service}.render({value})"))
    }

    // Type-driven Debug emission over an already-bound value: integers,
    // bool, char, local implementations and nested Option and tuple shapes.
    fn fmt_debug_push_typed(
        &mut self,
        buf: &str,
        ty: ty::Ty<'tcx>,
        value: String,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // Debug for every reference type forwards to its referent.
        let ty = ty.peel_refs();
        let ty = crate::types::nonzero_primitive(self.tcx, ty).unwrap_or(ty);
        if self.program.types.opaque_error_box(ty) {
            let carrier = self.program.types.opaque_error_carrier();
            let text = self.fmt_service("BaOpaqueErrorDebug", carrier, &value)?;
            lines.push(format!("{buf}.push({text})"));
            return Ok(());
        }
        // Box forwards Debug through a shared borrow. Dispatch the inner
        // formatter as a call so recursive nodes do not expand inline.
        if let Some(inner) = self.program.types.boxed_value(ty) {
            let text = self.fmt_debug_invoke(inner, format!("({value}).get()"))?;
            lines.push(format!("{buf}.push({text})"));
            return Ok(());
        }
        if self.program.types.format_arguments(ty) {
            lines.push(format!("{buf}.push((({value}).text).clone())"));
            return Ok(());
        }
        if self.unix_debug_path(ty) {
            self.helper("baFmtDebugUnixPath");
            lines.push(format!("{buf}.push(baFmtDebugUnixPath(({value}).encoded[..]))"));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Param(_) | ty::Alias(..)) {
            let debug = self.tcx.get_diagnostic_item(sym::Debug).ok_or("no Debug")?;
            let proven = match ty.kind() {
                ty::Param(param) => self.caller_param_has_trait(param.index, debug),
                _ => self.trait_bound_proven(debug, ty),
            };
            if !proven && !self.adapter_debug_bound(ty, debug) {
                return Err("missing Debug bound".into());
            }
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, debug, [ty]));
            let witness = crate::types::trait_name(self.tcx, debug);
            lines.push(format!("{buf}.push({witness}.debug_text({value}))"));
            return Ok(());
        }
        if let Some(element) = self.program.types.slice_iter_element(ty)
            .or_else(|| self.program.types.mutable_slice_iter_element(ty))
            && let Some(def) = ty.ty_adt_def()
            && Some(def.did().krate) == self.tcx.lang_items().clone_fn().map(|id| id.krate)
        {
            let name = self.tcx.item_name(def.did());
            return self.fmt_debug_slice_iter(buf, name.as_str(), element, value, lines);
        }
        if self.program.types.shared_text(ty) {
            self.helper("baFmtDebugText");
            lines.push(format!("{buf}.push(baFmtDebugText({value}, true))"));
            return Ok(());
        }
        if let Some((key, element)) = self.program.types.tree_map_parts(ty) {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if !key.is_freeze(self.tcx, env)
                || !element.is_freeze(self.tcx, env)
                || !self.program.types.cloneable_data(key)
                || !self.program.types.cloneable_data(element)
                || self.handwritten_clone(key)
                || self.handwritten_clone(element)
            {
                return Err("fmt debug tree map element".into());
            }
            let at = self.unique_local("baFmtMapAt".into());
            let pair = self.unique_local("baFmtMapPair".into());
            let mut key_lines = Vec::new();
            let mut value_lines = Vec::new();
            self.fmt_debug_push_typed(buf, key, format!("{pair}.0"), &mut key_lines)?;
            self.fmt_debug_push_typed(buf, element, format!("{pair}.1"), &mut value_lines)?;
            lines.push(format!(
                "{{ let {at}: u64 = 0u64
{buf}.push(\"{{\")
while {at} < {value}.len() {{
if {at} != 0u64 {{ {buf}.push(\", \") }}
let {pair} = {value}[{at}].clone()
{}
{buf}.push(\": \")
{}
{at} = {at} + 1u64
}}
{buf}.push(\"}}\")
}}",
                key_lines.join("\n"),
                value_lines.join("\n")
            ));
            return Ok(());
        }
        // The vector cursor stores only unconsumed elements. Format these
        // through indexed reads, including when the cursor itself is borrowed
        // from another sequence. Debug must not advance or clone the cursor.
        if let Some(item) = self.program.types.vec_into_iter_item(ty) {
            lines.push(format!("{buf}.push(\"IntoIter(\")"));
            self.fmt_debug_push_sequence(buf, item, value, lines)?;
            lines.push(format!("{buf}.push(\")\")"));
            return Ok(());
        }
        if let Some(item) = self.program.types.sequence_cursor_item(ty) {
            // Ordered map cursors expose only the remaining entries to Debug.
            let cursor = self.unique_local("baFmtCursor".into());
            lines.push(format!("let {cursor} = ({value}).clone()"));
            return self.fmt_debug_push_sequence(buf, item, format!("{cursor}.items"), lines);
        }
        if let Some(element) = self.fmt_debug_sequence_element(ty) {
            return self.fmt_debug_push_sequence(buf, element, value, lines);
        }
        if matches!(ty.kind(), ty::Float(..)) {
            lines.push(self.fmt_float_call(buf, ty, &value, "?")?);
            return Ok(());
        }
        if ty.is_bool() {
            lines.push(format!(
                "if {value} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }}"
            ));
            return Ok(());
        }
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            self.helper("baFmtDebugText");
            lines.push(format!("{buf}.push(baFmtDebugText({value}, true))"));
            return Ok(());
        }
        if matches!(ty.kind(), ty::Char) {
            self.helper("baFmtDebugText");
            lines.push(format!(
                "{buf}.push(baFmtDebugText(std.text.from_scalar({value}), false))"
            ));
            return Ok(());
        }
        match ty.kind() {
            ty::Uint(..) | ty::Int(..)
                if !matches!(
                    ty.kind(),
                    ty::Uint(rustc_middle::ty::UintTy::U128)
                        | ty::Int(rustc_middle::ty::IntTy::I128)
                ) =>
            {
                let conv = self.fmt_int_conv(ty, value)?;
                let push = if matches!(ty.kind(), ty::Int(..)) {
                    "push_i64"
                } else {
                    "push_u64"
                };
                lines.push(format!("std.text.{push}(mut {buf}, {conv})"));
                return Ok(());
            }
            ty::Adt(_, args) if self.program.types.integer_range(ty) => {
                // Range Debug prints both current bounds even after exhaustion.
                // Bind the pair once before projecting the two integer fields.
                let range = self.unique_local(format!("baFmtRange{}", lines.len()));
                let pair = self.ty(ty)?;
                lines.push(format!("let {range}: {pair} = {value}"));
                let bound = args.type_at(0);
                self.fmt_debug_push_typed(buf, bound, format!("{range}.0"), lines)?;
                lines.push(format!("{buf}.push(\"..\")"));
                self.fmt_debug_push_typed(buf, bound, format!("{range}.1"), lines)
            }
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                let inner_ty = args.type_at(0);
                let bind = self.unique_local(format!("baFmtOptN{}", lines.len()));
                let mut inner: Vec<String> = Vec::new();
                self.fmt_debug_push_typed(buf, inner_ty, bind.clone(), &mut inner)?;
                let body = inner.join("; ");
                lines.push(format!(
                    "{{ match {value} {{ .Some({bind}) => {{ {buf}.push(\"Some(\"); {body}; {buf}.push(\")\") }}, .None => {{ {buf}.push(\"None\") }} }} }}"
                ));
                return Ok(());
            }
            ty::Adt(..) if result_parts(self.tcx, ty).is_some() => {
                let (ok_ty, err_ty) = result_parts(self.tcx, ty).expect("result parts");
                let ok_bind = self.unique_local(format!("baFmtResOkN{}", lines.len()));
                let err_bind = self.unique_local(format!("baFmtResErrN{}", lines.len()));
                let mut ok_lines = Vec::new();
                let mut err_lines = Vec::new();
                self.fmt_debug_push_typed(buf, ok_ty, ok_bind.clone(), &mut ok_lines)?;
                self.fmt_debug_push_typed(buf, err_ty, err_bind.clone(), &mut err_lines)?;
                let ok_body = ok_lines.join("; ");
                let err_body = err_lines.join("; ");
                lines.push(format!(
                    "{{ match {value} {{ .Ok({ok_bind}) => {{ {buf}.push(\"Ok(\"); {ok_body}; {buf}.push(\")\") }}, .Err({err_bind}) => {{ {buf}.push(\"Err(\"); {err_body}; {buf}.push(\")\") }} }} }}"
                ));
                return Ok(());
            }
            ty::Tuple(elements) => {
                if elements.is_empty() {
                    lines.push(format!("{buf}.push(\"()\")"));
                    return Ok(());
                }
                let names: Vec<String> = (0..elements.len())
                    .map(|index| self.unique_local(format!("baFmtTupN{index}_{}", lines.len())))
                    .collect();
                lines.push(format!("let ({}) = {value}", names.join(", ")));
                lines.push(format!("{buf}.push(\"(\")"));
                for (index, (element, name)) in elements.iter().zip(names.iter()).enumerate() {
                    if index > 0 {
                        lines.push(format!("{buf}.push(\", \")"));
                    }
                    self.fmt_debug_push_typed(buf, element, name.clone(), lines)?;
                }
                if elements.len() == 1 {
                    lines.push(format!("{buf}.push(\",\")"));
                }
                lines.push(format!("{buf}.push(\")\")"));
                return Ok(());
            }
            ty::Adt(..) => {
                if let Some(arms) = self.fmt_parse_error_arms(ty, FmtCtor::Debug) {
                    lines.push(format!("{buf}.push(match ({value}).kind {{ {arms} }})"));
                    return Ok(());
                }
                if self.fmt_debug_push_derived_struct(buf, ty, value.clone(), lines)? {
                    return Ok(());
                }
                let text = self.fmt_debug_invoke(ty, value)?;
                lines.push(format!("{buf}.push({text})"));
                return Ok(());
            }
            _ => Err("fmt debug value".into()),
        }
    }

    // A foreign byte-slice wrapper may implement any escaping policy.
    // Keep its resolved Debug implementation as an explicit host obligation.
    fn fmt_byte_wrapper(&mut self, ty: ty::Ty<'tcx>, method: DefId, value: &str) -> Code {
        let ty::Adt(def, args) = *ty.kind() else { return Err("fmt debug nonlocal".into()) };
        if self.program.functions[&self.key].optional_reader.is_some()
            && def.did().krate == method.krate && args.is_empty() && def.is_enum()
            && self.program.types.is_copy(ty) && optional_reader::diagnostic(self.tcx, def.did())
        {
            let carrier = self.ty(ty)?;
            let service = format!("BaDebug_{}", self.program.types.external_name(def.did()));
            return self.fmt_service(&service, &carrier, value);
        }
        // A fieldless diagnostic tag has a complete representation, but
        // a dependency's handwritten Debug text is not the variant name.
        if !def.did().is_local()
            && def.did().krate == method.krate
            && def.is_enum()
            && args.is_empty()
            && def.variants().iter().all(|variant| variant.fields.is_empty())
            && self.program.types.is_copy(ty)
            && normalized_signature(self.tcx, self.key)?.inputs().iter().any(|&input| {
                self.program.types.io_error_enum(input)
                    && input.ty_adt_def().is_some_and(|error| {
                        error.all_fields().any(|field| {
                            field.ty(self.tcx, ty::GenericArgs::empty()).skip_normalization() == ty
                        })
                    })
            })
        {
            let carrier = self.ty(ty)?;
            let service = format!("BaDebug_{}", self.program.types.external_name(def.did()));
            return self.fmt_service(&service, &carrier, value);
        }
        if def.did().is_local()
            || def.did().krate != method.krate
            || !def.is_struct()
            || def.has_dtor(self.tcx)
            || args.iter().any(|arg| arg.as_region().is_none())
            || def.non_enum_variant().ctor_kind() != Some(hir::def::CtorKind::Fn)
        {
            return Err("fmt debug nonlocal".into());
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return Err("fmt debug nonlocal".into());
        };
        let field_ty = field.ty(self.tcx, args).skip_normalization();
        if !self.tcx.visibility(field.did).is_public()
            || !matches!(field_ty.kind(), ty::Ref(_, slice, hir::Mutability::Not)
                if matches!(slice.kind(), ty::Slice(item) if *item == self.tcx.types.u8))
        {
            return Err("fmt debug nonlocal".into());
        }
        let carrier = self.ty(ty)?;
        let service = format!("BaDebug_{}", self.program.types.external_name(def.did()));
        self.fmt_service(&service, &carrier, value)
    }

    // Invoke the local Debug implementation for a type over an already-bound
    // value string.
    fn fmt_debug_invoke(&mut self, ty: ty::Ty<'tcx>, value: String) -> Result<String, String> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Debug).ok_or("no Debug")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let targs = tcx.mk_args(&[ty.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt debug resolve")?;
        if !instance.def_id().is_local() {
            return self.fmt_byte_wrapper(ty, instance.def_id(), &value);
        }
        let key = self.call_key(instance.def_id(), instance.args)?;
        self.fmt_debug_call(key, value)
    }

    fn fmt_debug_call(&mut self, key: Key<'tcx>, value: String) -> Code {
        let Some(function) = self.program.functions.get(&key) else {
            if key.args.is_some() && self.program.functions.contains_key(&Key::original(key.id)) {
                self.request = Some(key);
            }
            return Err(format!("call to {}", self.tcx.def_path_str(key.id)));
        };
        if !function.effects.mutable.is_empty() {
            return Err("fmt debug effect".into());
        }
        self.calls.push(crate::program::Call {
            target: key,
            handles_error: false,
            origins: vec![],
        });
        let name = &function.name;
        Ok(format!("{name}({value})"))
    }

    // Invoke the local Debug implementation of a value, like Display: the
    // body is a text producer over the memory buffer.
    fn fmt_debug_text(&mut self, arg: &'tcx Expr<'tcx>) -> Result<String, String> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Debug).ok_or("no Debug")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let recv = self.check.expr_ty_adjusted(arg).peel_refs();
        if recv.is_ref() || recv.is_primitive() {
            return Err("fmt debug type".into());
        }
        let targs = tcx.mk_args(&[recv.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt debug resolve")?;
        if !instance.def_id().is_local() {
            let value = self.expr(arg)?;
            return self.fmt_byte_wrapper(recv, instance.def_id(), &value);
        }
        let key = self.call_key(instance.def_id(), instance.args)?;
        self.invoke(key, &[arg], None)
    }

    // Lower one derived-Debug write. debug_struct_field*_finish and
    // debug_tuple_field*_finish carry the whole record in one call; longer
    // chains nest field() over debug_struct/debug_tuple and are peeled here.
    // The emitted text matches the derive byte for byte: structs use
    // `Name { x: 1, y: 2 }`, tuples `Name(1, 2)`, unit forms the bare name.
    fn fmt_debug_write(
        &mut self,
        buf: &str,
        name: &str,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // Convenience forms on the formatter itself.
        for prefix in ["debug_struct_field", "debug_tuple_field"] {
            if name.starts_with(prefix) && name.ends_with("_finish") && self.fmt_param_use(receiver)
            {
                let tuple = prefix == "debug_tuple_field";
                let digits = name[prefix.len()..name.len() - "_finish".len()]
                    .parse::<usize>()
                    .map_err(|_| "fmt debug shape")?;
                let type_name = match args.first().map(|a| a.kind) {
                    Some(E::Lit(lit)) if let LitKind::Str(sym, ..) = lit.node => {
                        sym.as_str().to_string()
                    }
                    _ => return Err("fmt debug name".into()),
                };
                let mut fields: Vec<(Option<String>, &'tcx Expr<'tcx>)> = Vec::new();
                let mut at = 1;
                for _ in 0..digits {
                    if tuple {
                        let value = args.get(at).ok_or("fmt debug argc")?;
                        fields.push((None, value));
                        at += 1;
                    } else {
                        let field_name = match args.get(at).map(|a| a.kind) {
                            Some(E::Lit(lit)) if let LitKind::Str(sym, ..) = lit.node => {
                                sym.as_str().to_string()
                            }
                            _ => return Err("fmt debug field".into()),
                        };
                        let value = args.get(at + 1).ok_or("fmt debug argc")?;
                        fields.push((Some(field_name), value));
                        at += 2;
                    }
                }
                return self.fmt_debug_record(buf, &type_name, tuple, &fields, lines);
            }
        }
        // Longer chains nest field() over debug_struct/debug_tuple and end
        // in finish(). Peel them back to the formatter.
        if name != "finish" {
            return Err("fmt debug method".into());
        }
        let (type_name, tuple, fields) = self.fmt_debug_chain(receiver)?;
        self.fmt_debug_record(buf, &type_name, tuple, &fields, lines)
    }

    fn standard_debug_method(&self, id: DefId) -> bool {
        self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.get_diagnostic_item(sym::Debug).is_some_and(|tr| id.krate == tr.krate)
    }

    fn fmt_debug_chain(
        &self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<(String, bool, Vec<(Option<String>, &'tcx Expr<'tcx>)>), String> {
        let mut fields: Vec<(Option<String>, &'tcx Expr<'tcx>)> = Vec::new();
        let mut at = receiver;
        loop {
            let E::MethodCall(_, inner, margs, _) = at.kind else {
                return Err("fmt debug chain".into());
            };
            let Some(mid) = self.check.type_dependent_def_id(at.hir_id) else {
                return Err("fmt debug chain resolve".into());
            };
            if !self.standard_debug_method(mid) {
                return Err("custom fmt debug builder".into());
            }
            let mname = self.tcx.item_name(mid);
            match mname.as_str() {
                "field" => {
                    let (field_name, value) = if margs.len() == 2 {
                        match margs[0].kind {
                            E::Lit(lit) if let LitKind::Str(sym, ..) = lit.node => {
                                (Some(sym.as_str().to_string()), &margs[1])
                            }
                            _ => return Err("fmt debug field name".into()),
                        }
                    } else if margs.len() == 1 {
                        (None, &margs[0])
                    } else {
                        return Err("fmt debug field argc".into());
                    };
                    fields.push((field_name, value));
                    at = inner;
                }
                "debug_struct" | "debug_tuple" => {
                    if !self.fmt_param_use(inner) {
                        return Err("fmt debug base".into());
                    }
                    let type_name = match margs.first().map(|a| a.kind) {
                        Some(E::Lit(lit)) if let LitKind::Str(sym, ..) = lit.node => {
                            sym.as_str().to_string()
                        }
                        _ => return Err("fmt debug type name".into()),
                    };
                    fields.reverse();
                    return Ok((type_name, mname.as_str() == "debug_tuple", fields));
                }
                _ => return Err("fmt debug chain method".into()),
            }
        }
    }

    fn fmt_debug_record(
        &mut self,
        buf: &str,
        type_name: &str,
        tuple: bool,
        fields: &[(Option<String>, &'tcx Expr<'tcx>)],
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if fields.is_empty() {
            lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(type_name)));
            return Ok(());
        }
        let open = if tuple {
            format!("{type_name}(")
        } else {
            format!("{type_name} {{ ")
        };
        lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(&open)));
        for (index, (field_name, value)) in fields.iter().enumerate() {
            if index > 0 {
                lines.push(format!("{buf}.push(\", \")"));
            }
            if let Some(field_name) = field_name {
                lines.push(format!(
                    "{buf}.push(\"{}\")",
                    Self::fmt_escape(&format!("{field_name}: "))
                ));
            }
            // The derive passes &self.x: peel the shared reference.
            let mut inner = *value;
            while let E::AddrOf(_, _, next) = inner.kind {
                inner = next;
            }
            self.fmt_debug_push(buf, inner, lines)?;
        }
        let close = if tuple { ")" } else { " }" };
        lines.push(format!("{buf}.push(\"{close}\")"));
        Ok(())
    }

    // Width, fill and alignment on a local type are carried by the
    // Formatter, not applied to its text: an implementation that only
    // writes through write!/write_str never pads. Detect exactly that case
    // by scanning the resolved Display body: every use of the formatter
    // parameter must be the receiver of a write method. Forwarding the
    // formatter into another fmt call, padding explicitly or any other use
    // leaves the hole TODO.
    fn fmt_spec_ignored(&mut self, arg: &'tcx Expr<'tcx>) -> Result<bool, String> {
        use intravisit::{Visitor, walk_expr};
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let recv = self.check.expr_ty_adjusted(arg).peel_refs();
        let targs = tcx.mk_args(&[recv.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt display resolve")?;
        if !instance.def_id().is_local() {
            return Err("fmt display nonlocal".into());
        }
        let local = instance.def_id().expect_local();
        let body = tcx.hir_body_owned_by(local);
        let params = body.params;
        if params.len() != 2 {
            return Ok(false);
        }
        let PatKind::Binding(_, target, _, _) = params[1].pat.kind else {
            return Ok(false);
        };
        #[derive(Debug)]
        enum Use {
            Write,
            Forward,
            Unknown,
        }
        struct Scan<'a, 'tcx> {
            check: &'a rustc_middle::ty::TypeckResults<'tcx>,
            tcx: ty::TyCtxt<'tcx>,
            target: hir::HirId,
            uses: Vec<Use>,
        }
        impl<'tcx> Visitor<'tcx> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                match e.kind {
                    E::MethodCall(_, receiver, args, _) if self.is_use(receiver) => {
                        // The receiver position is a write only for the write
                        // helpers; any other method on the formatter may use
                        // the spec.
                        let name = self
                            .check
                            .type_dependent_def(e.hir_id)
                            .map(|(_, id)| self.check_ty_name(id));
                        match name.as_deref() {
                            Some(n) if n.starts_with("write_") || n.starts_with("debug_") => {
                                self.uses.push(Use::Write)
                            }
                            _ => self.uses.push(Use::Unknown),
                        }
                        for arg in args {
                            if self.is_use(arg) {
                                self.uses.push(Use::Forward);
                            } else {
                                self.visit_expr(arg);
                            }
                        }
                    }
                    E::MethodCall(_, receiver, args, _) => {
                        self.visit_expr(receiver);
                        for arg in args {
                            if self.is_use(arg) {
                                self.uses.push(Use::Forward);
                            } else {
                                self.visit_expr(arg);
                            }
                        }
                    }
                    E::Call(fun, args) => {
                        for (index, arg) in args.iter().enumerate() {
                            if self.is_use(arg) {
                                // UFCS write calls take the formatter first;
                                // anything else forwards it.
                                let write = index == 0
                                    && matches!(self.check.type_dependent_def(e.hir_id), Some((_, id)) if {
                                        let n = self.check_ty_name(id);
                                        n.starts_with("write_") || n.starts_with("debug_")
                                    });
                                self.uses
                                    .push(if write { Use::Write } else { Use::Forward });
                            } else {
                                self.visit_expr(arg);
                            }
                        }
                        if self.is_use(fun) {
                            self.uses.push(Use::Unknown);
                        } else {
                            self.visit_expr(fun);
                        }
                    }
                    _ => {
                        if self.is_use(e) {
                            self.uses.push(Use::Unknown);
                        }
                        walk_expr(self, e);
                    }
                }
            }
        }
        impl Scan<'_, '_> {
            fn is_use(&self, e: &Expr<'_>) -> bool {
                match e.kind {
                    E::Path(ref path) => matches!(
                        self.check.qpath_res(path, e.hir_id),
                        Res::Local(id) if id == self.target
                    ),
                    E::DropTemps(inner) | E::Use(inner, _) => self.is_use(inner),
                    E::Unary(UnOp::Deref, inner) | E::AddrOf(_, _, inner) => self.is_use(inner),
                    _ => false,
                }
            }
            fn check_ty_name(&self, id: rustc_span::def_id::DefId) -> String {
                self.tcx.item_name(id).to_string()
            }
        }
        let check = tcx.typeck(local);
        let mut scan = Scan {
            check,
            tcx,
            target,
            uses: Vec::new(),
        };
        scan.visit_expr(body.value);
        Ok(scan.uses.iter().all(|u| matches!(u, Use::Write)) && !scan.uses.is_empty())
    }

    // Is the resolved Display implementation exactly one `f.pad(..)` call?
    // Then the whole output is the padded piece and a width at the use site
    // applies to the implementation text as a whole, byte-exact through the
    // same padding primitives as text.
    fn fmt_pure_pad(&mut self, arg: &'tcx Expr<'tcx>) -> Result<bool, String> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let recv = self.check.expr_ty_adjusted(arg).peel_refs();
        let targs = tcx.mk_args(&[recv.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt display resolve")?;
        if !instance.def_id().is_local() {
            return Err("fmt display nonlocal".into());
        }
        let local = instance.def_id().expect_local();
        let body = tcx.hir_body_owned_by(local);
        if body.params.len() != 2 {
            return Ok(false);
        }
        let PatKind::Binding(_, target, _, _) = body.params[1].pat.kind else {
            return Ok(false);
        };
        let E::Block(block, None) = body.value.kind else {
            return Ok(false);
        };
        if !block.stmts.is_empty() {
            return Ok(false);
        }
        let Some(mut tail) = block.expr else {
            return Ok(false);
        };
        loop {
            match tail.kind {
                E::DropTemps(inner) | E::Use(inner, _) => tail = inner,
                _ => break,
            }
        }
        let E::MethodCall(_, receiver, [_piece], _) = tail.kind else {
            return Ok(false);
        };
        // The receiver nodes belong to the implementation body, so they
        // resolve through its own typeck results, not the use site's.
        let icheck = tcx.typeck(local);
        let is_pad = icheck
            .type_dependent_def(tail.hir_id)
            .is_some_and(|(_, id)| tcx.item_name(id).as_str() == "pad");
        if !is_pad {
            return Ok(false);
        }
        let mut target_use = false;
        let mut cursor = receiver;
        loop {
            match cursor.kind {
                E::Path(ref path) => {
                    target_use = matches!(
                        icheck.qpath_res(path, cursor.hir_id),
                        Res::Local(id) if id == target
                    );
                    break;
                }
                E::DropTemps(inner)
                | E::Use(inner, _)
                | E::Unary(UnOp::Deref, inner)
                | E::AddrOf(_, _, inner) => cursor = inner,
                _ => break,
            }
        }
        Ok(target_use)
    }

    fn fmt_display_text(&mut self, arg: &'tcx Expr<'tcx>, value: String) -> Result<String, String> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let recv = self.check.expr_ty_adjusted(arg).peel_refs();
        if recv.is_ref() || recv.is_primitive() {
            return Err("fmt display type".into());
        }
        let targs = tcx.mk_args(&[recv.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt display resolve")?;
        // A workspace dependency exports its translated Display body.
        let imported = self.program.functions.get(&Key::original(instance.def_id()))
            .is_some_and(|f| f.display_fmt && f.generics.is_empty())
            && self.program.types.imported_functions.contains(&instance.def_id());
        if !instance.def_id().is_local() && !imported {
            return Err("fmt display nonlocal".into());
        }
        let key = self.call_key(instance.def_id(), instance.args)?;
        if Self::fmt_repeatable(arg) {
            return self.invoke(key, &[arg], None);
        }
        // A complex operand is pre-bound by the caller: invoke would
        // re-evaluate it, so render the call directly. Display fmt bodies
        // take the receiver by value and mutate nothing else.
        let Some(function) = self.program.functions.get(&key) else {
            if key.args.is_some() && self.program.functions.contains_key(&Key::original(key.id)) {
                self.request = Some(key);
            }
            return Err(format!("call to {}", tcx.def_path_str(key.id)));
        };
        if !function.effects.mutable.is_empty() {
            return Err("fmt display effect".into());
        }
        self.calls.push(crate::program::Call {
            target: key,
            handles_error: false,
            origins: vec![self.origin(arg)],
        });
        let name = &function.name;
        Ok(format!("{name}({value})"))
    }

    // Capture the position before the arm can reassign it. The callee
    // accepts only the owner and the position, so a later argument cannot
    // independently change a previously evaluated index.
    fn loan_index_argument(
        &mut self,
        extraction: &'tcx Expr<'tcx>,
        param: usize,
        string_key: bool,
    ) -> Code {
        let mut argument = match extraction.kind {
            E::MethodCall(_, receiver, [index], _) => if param == 0 { receiver } else { index },
            E::Call(_, args) => args.get(param).ok_or("mutable loan index")?,
            _ => return Err("mutable loan index".into()),
        };
        while let E::AddrOf(_, _, inner) | E::Use(inner, _) | E::DropTemps(inner) = argument.kind {
            argument = inner;
        }
        let ty = self.check.expr_ty(argument).peel_refs();
        let expected = if string_key {
            ty.is_str() || matches!(ty.kind(), ty::Adt(def, _)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        } else {
            ty.is_usize()
        };
        if !expected
            || !(matches!(argument.kind, E::Lit(_)) || self.expr_local(argument).is_some())
        {
            return Err("mutable loan index not repeatable".into());
        }
        self.expr(argument)
    }

    fn loan_tree_probe(pairs: &str, at: &str, key: &str) -> String {
        format!(
            "let {at}: u64 = 0
    while {at} < {pairs}.len() && {pairs}[{at}].0 < {key} {{ {at} += 1 }}"
        )
    }

    fn loan_writeback_place(
        &mut self,
        owner_place: &str,
        loan: &crate::program::LoanProjection<'tcx>,
        loan_name: &str,
        head: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Code {
        let payload = format!("({loan_name}[0]).clone()");
        Ok(match &loan.kind {
            crate::program::LoanProjectionKind::Indexed(_)
            | crate::program::LoanProjectionKind::MapValue(_) => String::new(),
            crate::program::LoanProjectionKind::Whole(_) => {
                format!("{owner_place} = {payload}")
            }
            crate::program::LoanProjectionKind::Field(fields) => {
                let mut place = owner_place.to_string();
                for field in fields {
                    place.push('.');
                    place.push_str(field);
                }
                format!("{place} = {payload}")
            }
            crate::program::LoanProjectionKind::EnumVariant(variant) => {
                format!("{owner_place} = .{variant}({payload})")
            }
            crate::program::LoanProjectionKind::EnumVariantIndexed(variant, _, param) => {
                let argument = self.loan_index_argument(head, *param, false)?;
                let position = self.unique_local("baLoanPosition".into());
                let items = self.unique_local("baLoanItems".into());
                let copy = self.unique_local("baLoanCopy".into());
                setup.push(format!("let {position}: u64 = {argument}"));
                // Slot one holds the original owner. Replace only the selected
                // element with the final value of the loan in slot zero.
                format!(
                    "{{ match {loan_name}[1] {{ .{variant} {{ field0: {items} }} => {{
    let {copy} = ({items}).clone()
    {copy}[{position}] = {payload}
    {owner_place} = .{variant}({copy})
}}, _ => () }} }}"
                )
            }
            crate::program::LoanProjectionKind::EnumVariantKeyed(variant, _, param, field)
            | crate::program::LoanProjectionKind::EnumVariantKeyedInsert(variant, _, param, field, ..) => {
                let argument = self.loan_index_argument(head, *param, true)?;
                let key = self.unique_local("baLoanKey".into());
                let map = self.unique_local("baLoanMap".into());
                let copy = self.unique_local("baLoanCopy".into());
                let at = self.unique_local("baLoanPosition".into());
                let stored = self.unique_local("baStoredKey".into());
                setup.push(format!("let {key}: str = ({argument}).clone()"));
                let pairs = field.as_ref().map_or_else(|| copy.clone(), |name| format!("{copy}.{name}"));
                let probe = Self::loan_tree_probe(&pairs, &at, &key);
                // The original owner is exclusively borrowed, so the same key
                // must still exist at writeback. Preserve the stored key.
                format!(
                    "{{ match {loan_name}[1] {{ .{variant} {{ field0: {map} }} => {{
    let {copy} = ({map}).clone()
    {probe}
    assert {at} < {pairs}.len() && {pairs}[{at}].0 == {key}
    let {stored} = {pairs}[{at}].0.clone()
    {pairs}[{at}] = ({stored}, {payload})
    {owner_place} = .{variant}(move {copy})
}}, _ => () }} }}"
                )
            }
            crate::program::LoanProjectionKind::OptionalField(field) => {
                format!("{owner_place}.{field} = .Some({payload})")
            }
        })
    }

    fn loan_source(
        &self,
        extraction: &'tcx Expr<'tcx>,
    ) -> Option<(crate::program::LoanProjection<'tcx>, &'tcx Expr<'tcx>)> {
        let (id, args) = match extraction.kind {
            E::MethodCall(..) => (
                self.check.type_dependent_def_id(extraction.hir_id)?,
                self.check.node_args(extraction.hir_id),
            ),
            E::Call(fun, _) => {
                let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
                    return None;
                };
                (id, args.skip_binder())
            }
            _ => return None,
        };
        let (target, types) = self.resolved(id, args);
        if !target.is_local() {
            return None;
        }
        let key = self.call_key(target, types).ok()?;
        let loan = self.program.functions.get(&key)?.loan_projection.clone()?;
        let owner = match extraction.kind {
            E::MethodCall(_, receiver, args, _) => {
                if loan.input == 0 { receiver } else { args.get(loan.input - 1)? }
            }
            E::Call(_, args) => args.get(loan.input)?,
            _ => return None,
        };
        Some((loan, owner))
    }

    // A local copy-out loan must write back before the owner becomes
    // observable. Only accept a direct parameter with no later reads or
    // writes. In a nested block a loop could return to an earlier use.
    fn copy_out_loan_alias(
        &mut self,
        init: &'tcx Expr<'tcx>,
        key: hir::HirId,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let (owner, direct) = if let Some((loan, owner)) = self.loan_source(init) {
            if !matches!(
                loan.kind,
                crate::program::LoanProjectionKind::OptionalField(_)
                    | crate::program::LoanProjectionKind::EnumVariantKeyedInsert(..)
                    | crate::program::LoanProjectionKind::EnumVariantIndexed(..)
                    | crate::program::LoanProjectionKind::EnumVariantKeyed(_, None, ..)
            ) || self.check.expr_ty_adjusted(owner).peel_refs() != self.check.expr_ty(owner).peel_refs()
            {
                return Ok(false);
            }
            (owner, None)
        } else if let Some(payload) = self.program.types.mutable_loan_payload(self.check.raw.expr_ty(init))
            && let Some((base, field)) = crate::program::optional_loan_field(
                &self.program.types, self.check.raw, init, payload,
            )
        {
            (base, Some(field))
        } else {
            return Ok(false);
        };
        let E::Path(ref path) = owner.kind else { return Ok(false) };
        let Res::Local(root) = self.check.qpath_res(path, owner.hir_id) else { return Ok(false) };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if !body.params.iter().any(|param| matches!(param.pat.kind,
            PatKind::Binding(_, id, _, None) if id == root))
        {
            return Ok(false);
        }
        struct OtherUse<'a, 'tcx> {
            check: &'a Checked<'tcx>,
            owner: hir::HirId,
            root: hir::HirId,
            found: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for OtherUse<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if matches!(expr.kind, E::Closure(..))
                    || (expr.hir_id != self.owner && matches!(expr.kind, E::Path(ref path)
                        if self.check.qpath_res(path, expr.hir_id) == Res::Local(self.root)))
                {
                    self.found = true;
                } else {
                    intravisit::walk_expr(self, expr);
                }
            }
        }
        let mut scan = OtherUse { check: &self.check, owner: owner.hir_id, root, found: false };
        let E::Block(block, _) = body.value.kind else { return Ok(false) };
        let position = block.stmts.iter().position(|stmt| {
            matches!(stmt.kind, hir::StmtKind::Let(local)
                if local.init.is_some_and(|value| value.hir_id == init.hir_id))
        });
        if let Some(position) = position {
            for stmt in &block.stmts[position + 1..] {
                intravisit::Visitor::visit_stmt(&mut scan, stmt);
            }
            if let Some(tail) = block.expr {
                intravisit::Visitor::visit_expr(&mut scan, tail);
            }
        } else {
            intravisit::Visitor::visit_expr(&mut scan, body.value);
        }
        if scan.found {
            return Ok(false);
        }
        let (name, value, writeback) = if let Some(field) = direct {
            let base = self.expr(owner)?;
            let name = self.local_name(key);
            let value = format!(
                "match {base}.{field} {{ .Some(value) => [(value).clone()], .None => {{ assert false }} }}"
            );
            let writeback = format!("{base}.{field} = .Some({name}[0].clone())");
            (name, value, writeback)
        } else {
            let Some((name, value, writeback, _, setup)) =
                self.mutable_loan_receiver_parts(init, &[])?
            else {
                return Ok(false);
            };
            lines.extend(setup);
            (name, value, writeback)
        };
        lines.push(format!("let {name} = {value}"));
        lines.push(format!("defer {writeback}"));
        self.bindings.insert(key, format!("{name}[0]"));
        self.aliases.insert(key, root);
        Ok(true)
    }

    // Indexed loans are live one-element views. Bind the call once and
    // write through element zero, including in returns and before a fail.
    fn indexed_loan_alias(
        &mut self,
        init: &'tcx Expr<'tcx>,
        key: hir::HirId,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some((loan, owner)) = self.loan_source(init) else {
            return Ok(false);
        };
        if !loan.kind.is_indexed() {
            return Ok(false);
        }
        // An implicit DerefMut may select different storage and run code.
        // The invocation below must receive the actual owner directly.
        if self.check.expr_ty_adjusted(owner).peel_refs() != self.check.expr_ty(owner).peel_refs() {
            return Ok(false);
        }
        let owner = match owner.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) => place,
            _ => owner,
        };
        let ty::Adt(def, args) = self.check.expr_ty(owner).peel_refs().kind() else {
            return Ok(false);
        };
        // An indexed projection may select a vector field of a local
        // struct. The callee validates each returned slice against its
        // owner, so the caller need not repeat the field or index lookup.
        let supported = if self.tcx.is_diagnostic_item(sym::Vec, def.did()) {
            args.type_at(0) == self.check.expr_ty(init).peel_refs()
        } else {
            (def.is_struct() && def.did().is_local())
                || self.program.types.tree_map(self.check.expr_ty(owner).peel_refs())
        };
        if !supported || !self.local_field_place(owner) {
            return Ok(false);
        }
        let root = self.place_root(owner).ok_or("mutable loan owner place")?;
        self.loan_claimed = true;
        let view = self.expr(init)?;
        if std::mem::take(&mut self.loan_claimed) {
            return Err("unresolved mutable loan call".into());
        }
        let name = self.local_name(key);
        lines.push(format!("let {name} = {view}"));
        self.bindings.insert(key, loan.kind.slot(&name));
        self.aliases.insert(key, root);
        Ok(true)
    }

    fn none_pattern(&self, pat: &'tcx Pat<'tcx>) -> bool {
        if let PatKind::Expr(p) = pat.kind
            && let PatExprKind::Path(ref path) = p.kind
            && let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, p.hir_id)
        {
            return self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionNone);
        }
        false
    }

    fn some_payload(&self, pat: &'tcx Pat<'tcx>) -> Option<&'tcx Pat<'tcx>> {
        self.variant_field(pat, crate::LangItem::OptionSome)
    }

    fn variant_field(&self, pat: &'tcx Pat<'tcx>, item: crate::LangItem) -> Option<&'tcx Pat<'tcx>> {
        let PatKind::TupleStruct(ref path, [inner], dots) = pat.kind else {
            return None;
        };
        let ctor = self.check.qpath_res(path, pat.hir_id).opt_def_id()?;
        if dots.as_opt_usize().is_some() || !self.tcx.is_lang_item(self.tcx.parent(ctor), item) {
            return None;
        }
        Some(inner)
    }

    fn some_binding(&self, pat: &'tcx Pat<'tcx>) -> Option<hir::HirId> {
        let inner = self.some_payload(pat)?;
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else {
            return None;
        };
        Some(key)
    }

    // Compare the borrowed payloads in place. A tuple of the Option owners
    // would move them before the caller can inspect a mismatch. Only one
    // call is allowed, with exactly the two borrowed bindings as operands.
    fn option_pair_comparison(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let E::Tup([a, b]) = head.kind else { return Ok(None) };
        let [present, absent] = arms else { return Ok(None) };
        let PatKind::Tuple([x, y], dots) = present.pat.kind else { return Ok(None) };
        let (Some(x), Some(y)) = (self.some_binding(x), self.some_binding(y)) else {
            return Ok(None);
        };
        let E::Binary(op, lhs, rhs) = present.body.kind else { return Ok(None) };
        if present.guard.is_some() || absent.guard.is_some() || dots.as_opt_usize().is_some()
            || !matches!(absent.pat.kind, PatKind::Wild)
            || !matches!(absent.body.kind, E::Lit(lit) if matches!(lit.node, LitKind::Bool(_)))
            || self.expr_local(lhs) != Some(x) || self.expr_local(rhs) != Some(y)
        {
            return Ok(None);
        }
        let mut owners = Vec::new();
        for (expr, binding) in [(a, x), (b, y)] {
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = expr.kind
                else { return Ok(None) };
            let ty::Ref(_, payload, hir::Mutability::Not) = *self.check.node_type(binding).kind()
                else { return Ok(None) };
            if !self.fixed_local(place) || !self.check.expr_adjustments(place).is_empty()
                || !self.check.expr_adjustments(expr).is_empty()
                || self.program.types.option_payload(self.check.expr_ty(place)) != Some(payload)
            {
                return Ok(None);
            }
            owners.push(self.expr(place)?);
        }
        let (left, right) = (self.local_name(x), self.local_name(y));
        let Some(test) = self.cross_projection_equality(present.body, op.node.as_str(), lhs, rhs)?
            else { return Ok(None) };
        let fallback = self.expr(absent.body)?;
        Ok(Some(format!(
            "match {} {{ .Some({left}) => match {} {{ .Some({right}) => {test}, .None => {fallback} }}, .None => {fallback} }}",
            owners[0], owners[1]
        )))
    }

    // Move the nested Option only when every arm can restore the entire
    // place before executing any user code. An exclusive, stable place
    // prevents the transient move from being observed through an alias.
    fn nested_option_take(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let ty::Ref(_, state, hir::Mutability::Mut) = *self.check.expr_ty(head).kind() else {
            return Ok(None);
        };
        let types = &self.program.types;
        if types.option_payload(state).and_then(|ty| types.option_payload(ty)).is_none()
            || arms.iter().any(|arm| arm.guard.is_some())
        {
            return Ok(None);
        }
        let Some((take, binding, inner)) = arms.iter().find_map(|arm| {
            let slot = self.some_payload(arm.pat)?;
            let PatKind::Binding(_, binding, _, inner) = slot.kind else {
                return None;
            };
            Some((arm, binding, inner))
        }) else {
            return Ok(None);
        };
        if inner.is_some_and(|pat| !self.some_payload(pat).is_some_and(|part| matches!(part.kind, PatKind::Wild)))
            || !matches!(take.body.kind, E::MethodCall(_, receiver, [], _)
                if self.check.type_dependent_def_id(take.body.hir_id).is_some_and(|id|
                    self.is_option_method(id) && self.tcx.item_name(id).as_str() == "take")
                && matches!(receiver.kind, E::Path(ref path)
                    if self.check.qpath_res(path, receiver.hir_id) == Res::Local(binding)))
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(head, &mut lines)? else { return Ok(None) };
        if !lines.is_empty() {
            return Ok(None);
        }
        let item = self.unique_local(format!("baTaken{}", head.hir_id.local_id.as_u32()));
        let mut branches = Vec::new();
        for arm in arms {
            if arm.hir_id == take.hir_id {
                let value = if inner.is_some() { format!(".Some({item})") } else { item.clone() };
                let body = block(&[format!("{place} = .Some(.None)"), value.clone()]);
                branches.push(format!(".Some({value}) => {body},"));
                continue;
            }
            let pattern = if self.none_pattern(arm.pat) {
                ".None"
            } else if self.some_payload(arm.pat).is_some_and(|part| self.none_pattern(part)) {
                ".Some(.None)"
            } else {
                return Err("unproven nested option reconstruction".into());
            };
            let body = block(&[format!("{place} = {pattern}"), self.expr(arm.body)?]);
            branches.push(format!("{pattern} => {body},"));
        }
        let held = self.unique_local(format!("baState{}", head.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {held}: {} = move {place}", self.ty(state)?),
            format!("match move {held} {}", block(&branches)),
        ])))
    }

    // Two adjacent arms sometimes repeat the same one-payload constructor:
    // the first arm is guarded and the second handles the same values when
    // that guard fails. Return the two payload bindings only when the shapes
    // match exactly; partial or nested patterns still need ordinary matching.
    fn same_constructor_bindings(
        &self,
        left: &'tcx Pat<'tcx>,
        right: &'tcx Pat<'tcx>,
    ) -> Option<(hir::HirId, hir::HirId)> {
        let one = |pat: &'tcx Pat<'tcx>| {
            let PatKind::TupleStruct(ref path, [inner], dots) = pat.kind else {
                return None;
            };
            if dots.as_opt_usize().is_some() {
                return None;
            }
            let ctor = self.check.qpath_res(path, pat.hir_id).opt_def_id()?;
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else {
                return None;
            };
            Some((ctor, key))
        };
        let (left_ctor, left_key) = one(left)?;
        let (right_ctor, right_key) = one(right)?;
        (left_ctor == right_ctor).then_some((left_key, right_key))
    }

    // Both match and if let bind the element of the one-slot view. Limit
    // that binding to the Some arm and reject escaping or overlapping uses.
    fn loan_arm(
        &mut self,
        kind: &crate::program::LoanProjectionKind,
        owner: Option<hir::HirId>,
        key: hir::HirId,
        body: &'tcx Expr<'tcx>,
        output: Ty<'tcx>,
    ) -> Code {
        if let Some(root) = owner {
            let mut scan = KeyUseScan {
                check: &self.check,
                key: root,
                found: false,
            };
            intravisit::Visitor::visit_expr(&mut scan, body);
            if scan.found {
                return Err("mutable loan owner overlap".into());
            }
        }
        let region_escape = output.walk().any(|arg| {
            arg.as_region()
                .is_some_and(|region| region != self.tcx.lifetimes.re_static)
        });
        if self.program.types.borrowed(output) || region_escape {
            return Err("mutable loan escape".into());
        }
        let mut scan = LoanBindingScan {
            lower: self,
            key,
            wrapper: false,
            violation: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, body);
        if scan.violation {
            return Err("mutable loan binding escape".into());
        }
        let binding = self.local_name(key);
        let saved = self.bindings.insert(key, kind.slot(&binding));
        let lowered = self.direct_value(body);
        if let Some(previous) = saved {
            self.bindings.insert(key, previous);
        } else {
            self.bindings.remove(&key);
        }
        lowered
    }

    // The caller supplies the backing buffer, width and number of complete
    // chunks already consumed. Advance before a possible early exit.
    fn conditional_mutable_chunk(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, receiver, [], _) = local.init.kind else {
            return Ok(None);
        };
        let cursor = match *self.check.expr_ty(receiver).kind() {
            ty::Ref(_, ty, hir::Mutability::Mut) => ty,
            _ if self.expr_local(receiver).is_some_and(|id| self.directed.parts.contains(&id)) =>
                self.check.expr_ty(receiver),
            _ => return Ok(None),
        };
        let ty::Adt(def, args) = *cursor.kind() else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(local.init.hir_id) else {
            return Ok(None);
        };
        if !crate::types::is_chunks_exact_mut(self.tcx, def.did())
            || !self.tcx.is_lang_item(method, crate::LangItem::IteratorNext)
            || self.check.node_args(local.init.hir_id).type_at(0) != cursor
        {
            return Ok(None);
        }
        let key = self.some_binding(local.pat).ok_or("mutable chunk pattern")?;
        let root = self.expr_local(receiver).ok_or("mutable chunk cursor place")?;
        let place = if self.directed.parts.contains(&root) {
            self.local_name(root)
        } else {
            let index = *self.origins.get(&root).ok_or("mutable chunk cursor parameter")?;
            self.effects.mutable.insert(index);
            self.bindings.get(&root).ok_or("mutable chunk cursor")?.clone()
        };
        // Rust permits replacing the iterator while the returned slice is
        // live. An offset into the replacement buffer would be incorrect.
        let E::Block(arm, _) = yes.kind else {
            return Err("mutable chunk arm".into());
        };
        if self.local_use_count(arm, root) != 0 {
            return Err("mutable chunk cursor overlap".into());
        }
        let element = args.types().next().ok_or("mutable chunk element")?;
        if wide_int(element) || !(element.is_numeric() || element.is_bool() || element.is_char()) {
            return Err("mutable chunk element".into());
        }
        let at = self.unique_local(format!("baChunk{}", local.init.hir_id.local_id.as_u32()));
        let chunk = MutableSliceChunk {
            source: format!("{place}.data"),
            width: format!("{place}.width"),
            at: at.clone(),
            window: None,
        };
        self.mutable_slice_chunks.insert(key, chunk);
        let body = self.expr(yes);
        self.mutable_slice_chunks.remove(&key);
        let advance = block(&[
            format!("let {at} = {place}.front"),
            format!("{place}.front += 1"),
            body?,
        ]);
        let mut code = format!(
            "if {place}.front < {place}.data.len() / {place}.width - {place}.back {advance}"
        );
        if let Some(no) = no {
            code.push_str(&format!(" else {}", self.expr(no)?));
        }
        Ok(Some(code))
    }

    fn conditional_indexed_loan(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
        output: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let Some((loan, owner)) = self.loan_source(local.init) else {
            return Ok(None);
        };
        if !loan.kind.is_indexed() {
            return Ok(None);
        }
        let key = self.some_binding(local.pat).ok_or("indexed loan binding")?;
        if self.check.expr_ty_adjusted(owner).peel_refs() != self.check.expr_ty(owner).peel_refs() {
            return Err("adjusted mutable loan owner".into());
        }
        let root = self.place_root(owner).ok_or("mutable loan owner place")?;
        self.loan_claimed = true;
        let subject = self.value(local.init)?;
        if std::mem::take(&mut self.loan_claimed) {
            return Err("unresolved mutable loan call".into());
        }
        let binding = self.local_name(key);
        let yes = self.loan_arm(&loan.kind, Some(root), key, yes, output)?;
        let no = no.map(|branch| self.direct_value(branch)).transpose()?
            .unwrap_or_else(|| "()".into());
        Ok(Some(format!(
            "match {subject} {{ .Some({binding}) => {yes}, .None => {no} }}"
        )))
    }

    // These owners have stable, directly indexable storage. Check the
    // unadjusted type too, so a user DerefMut cannot be skipped.
    fn mutable_slice_end(
        &mut self,
        lookup: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let E::MethodCall(_, owner, [], _) = lookup.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(lookup.hir_id) else {
            return Ok(None);
        };
        if !self.inherent_slice_method(id, &["first_mut", "last_mut"])
            || !self.local_field_place(owner)
        {
            return Ok(None);
        }
        let ty = self.check.expr_ty(owner).peel_refs();
        if !matches!(ty.kind(), ty::Slice(_) | ty::Array(..))
            && !ty.ty_adt_def().is_some_and(|def| {
                self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
            })
        {
            return Err("mutable slice receiver".into());
        }
        let mut setup = Vec::new();
        let Some(base) = self.exclusive_place(owner, &mut setup)? else {
            return Ok(None);
        };
        if !setup.is_empty() {
            return Err("computed mutable slice owner".into());
        }
        let target = if self.tcx.item_name(id).as_str() == "last_mut" {
            format!("{base}[{base}.len() - 1]")
        } else {
            format!("{base}[0]")
        };
        Ok(Some((base, target)))
    }

    // A unit match can use the indexed element directly. The guard runs
    // only for a present element and a failing guard selects the fallback.
    fn slice_end_match(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let [some, fallback] = arms else {
            return Ok(None);
        };
        let Some((base, target)) = self.mutable_slice_end(head)? else {
            return Ok(None);
        };
        let Some(key) = self.some_binding(some.pat) else {
            return Ok(None);
        };
        if fallback.guard.is_some() {
            return Ok(None);
        }
        match fallback.pat.kind {
            PatKind::Wild => {}
            _ if some.guard.is_none() && self.none_pattern(fallback.pat) => {}
            _ => return Ok(None),
        }
        let mut scan = PayloadUses::new(self, key);
        if let Some(guard) = some.guard {
            intravisit::Visitor::visit_expr(&mut scan, guard);
        }
        intravisit::Visitor::visit_expr(&mut scan, some.body);
        if scan.violation {
            return Err("mutable match binding escape".into());
        }
        self.bindings.insert(key, target);
        let guard = some.guard.map(|g| self.expr(g)).transpose();
        let yes = self.expr(some.body);
        self.bindings.remove(&key);
        let mut condition = format!("{base}.len() > 0");
        if let Some(test) = guard? {
            condition = format!("(if {condition} {{ {test} }} else {{ false }})");
        }
        let no = self.expr(fallback.body)?;
        Ok(Some(format!("if {condition} {{ {} }} else {{ {no} }}", yes?)))
    }

    fn mutable_loan_match(
        &mut self,
        head: &'tcx Expr<'tcx>,
    ) -> Result<
        Option<(
            crate::program::LoanProjection<'tcx>,
            Option<hir::HirId>,
            String,
            String,
        )>,
        String,
    > {
        let mut extraction = head;
        while let E::DropTemps(inner) | E::Use(inner, _) = extraction.kind {
            extraction = inner;
        }
        let Some((loan, owner)) = self.loan_source(extraction) else {
            return Ok(None);
        };
        if self.check.expr_ty_adjusted(owner).peel_refs() != self.check.expr_ty(owner).peel_refs() {
            return Err("adjusted mutable loan owner".into());
        }
        self.loan_claimed = true;
        let subject = self.value(head)?;
        if std::mem::take(&mut self.loan_claimed) {
            return Err("unresolved mutable loan call".into());
        }
        let mut setup = Vec::new();
        let Some(owner_place) = self.exclusive_place(owner, &mut setup)? else {
            return Err("mutable loan owner place".into());
        };
        if !setup.is_empty() {
            return Err("computed mutable loan owner".into());
        }
        Ok(Some((loan, self.place_root(owner), owner_place, subject)))
    }

    // Struct-variant match ergonomics can hand out several disjoint mutable
    // field loans at once. Blood has no stored mutable loans, so bind a copy
    // of every field and reconstruct the variant with a deferred store. The
    // scan below rejects owner overlap and alias escapes; disjoint field
    // copies therefore observe the same method calls and early-error state.
    fn struct_variant_writeback(
        &self,
        head: &'tcx Expr<'tcx>,
        arm: &'tcx hir::Arm<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<StructVariantWriteback<'tcx>> {
        if arm.guard.is_some() || self.program.types.borrowed(output) {
            return None;
        }
        if self
            .program
            .types
            .mutable_view_output(normalized_signature(self.tcx, self.key).ok()?.output())
        {
            return None;
        }
        let PatKind::Struct(ref path, pattern_fields, _) = arm.pat.kind else {
            return None;
        };
        let ctor = self.check.qpath_res(path, arm.pat.hir_id).opt_def_id()?;
        let variant_did = if self.tcx.def_kind(ctor) == hir::def::DefKind::Variant {
            ctor
        } else {
            self.tcx.parent(ctor)
        };
        if self.tcx.def_kind(variant_did) != hir::def::DefKind::Variant {
            return None;
        }
        let place = match head.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) => place,
            _ => head,
        };
        let mut root = place;
        while let E::Field(base, _) = root.kind {
            let ty = self.check.expr_ty(base).peel_refs();
            let def = ty.ty_adt_def()?;
            if self.check.expr_ty_adjusted(base).peel_refs() != ty
                || !def.is_struct()
                || !def.did().is_local()
                || def.has_dtor(self.tcx)
            {
                return None;
            }
            root = base;
        }
        let E::Path(ref head_path) = root.kind else {
            return None;
        };
        let Res::Local(scrut) = self.check.qpath_res(head_path, root.hir_id) else {
            return None;
        };
        let scrut_ty = self.check.expr_ty(head);
        let ty::Adt(adt, args) = scrut_ty.peel_refs().kind() else {
            return None;
        };
        if !adt.did().is_local() || !adt.is_enum() || adt.has_dtor(self.tcx) {
            return None;
        }
        let variant = adt
            .variants()
            .iter()
            .find(|variant| variant.def_id == variant_did)?;
        // A fixed mutable reference may replace the whole state after
        // working on scalar fields or owned index buffers. The old payload
        // is then dead and must not overwrite that replacement on exit.
        let mut replacements = Vec::new();
        if matches!(scrut_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && matches!(head.kind, E::Path(_)) && self.fixed_local(head)
            && variant.fields.iter().all(|field| {
                let t = self.tcx.type_of(field.did).instantiate(self.tcx, args).skip_normalization();
                t.is_usize() || matches!(t.kind(), ty::Adt(d, a)
                    if d.is_box() && self.program.types.global_allocator(a)
                        && matches!(a.type_at(0).kind(), ty::Slice(u) if u.is_usize()))
            })
        {
            struct Replace<'a, 'tcx> {
                check: &'a Checked<'tcx>,
                owner: hir::HirId,
                bad: bool,
                writes: Vec<hir::HirId>,
            }
            impl<'tcx> intravisit::Visitor<'tcx> for Replace<'_, 'tcx> {
                fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                    if let E::Assign(lhs, rhs, _) = e.kind
                        && let E::Unary(UnOp::Deref, place) = lhs.kind
                        && let E::Path(ref path) = place.kind
                        && self.check.qpath_res(path, place.hir_id) == Res::Local(self.owner)
                    {
                        self.writes.push(lhs.hir_id);
                        self.visit_expr(rhs);
                        return;
                    }
                    if let E::Path(ref path) = e.kind
                        && self.check.qpath_res(path, e.hir_id) == Res::Local(self.owner)
                    {
                        self.bad = true;
                    }
                    if let E::Closure(closure) = e.kind {
                        self.bad |= self.check.tcx.upvars_mentioned(closure.def_id)
                            .is_some_and(|vars| vars.contains_key(&self.owner));
                    }
                    intravisit::walk_expr(self, e);
                }
            }
            let mut scan = Replace { check: &self.check, owner: scrut, bad: false, writes: Vec::new() };
            intravisit::Visitor::visit_expr(&mut scan, arm.body);
            if !scan.bad { replacements = scan.writes; }
        }
        let mut bindings_by_name = HashMap::new();
        for field in pattern_fields {
            match field.pat.kind {
                PatKind::Binding(_, key, _, None) => {
                    bindings_by_name.insert(field.ident.name.as_str().to_owned(), key);
                }
                PatKind::Wild => {}
                _ => return None,
            }
        }
        let serial = arm.pat.hir_id.local_id.as_u32();
        let mut fields = Vec::new();
        let mut mutable_bindings = 0usize;
        for (index, field) in variant.fields.iter().enumerate() {
            let field_ty = self
                .tcx
                .type_of(field.did)
                .instantiate(self.tcx, args)
                .skip_normalization();
            if replacements.is_empty() && !self.program.types.cloneable_data(field_ty) {
                return None;
            }
            let key = bindings_by_name.get(field.name.as_str()).copied();
            if let Some(key) = key {
                match self.check.instantiate(self.check.node_type(key)).kind() {
                    ty::Ref(_, _, hir::Mutability::Mut) => {}
                    ty::Ref(_, _, hir::Mutability::Not) if !replacements.is_empty() => {}
                    _ => return None,
                }
                mutable_bindings += 1;
                let mut scan = WritebackScan {
                    check: &self.check,
                    key,
                    scrut,
                    replacing_indices: !replacements.is_empty(),
                    allowed: HashSet::new(),
                    violation: false,
                };
                intravisit::Visitor::visit_expr(&mut scan, arm.body);
                if scan.violation {
                    return None;
                }
            }
            fields.push(StructVariantField {
                key,
                name: ident(field.name),
                source: self.unique_local(format!("baSwsrc{serial}_{index}")),
                copy: self.unique_local(format!("baSwcopy{serial}_{index}")),
            });
        }
        if mutable_bindings == 0 {
            return None;
        }
        Some(StructVariantWriteback {
            scrut,
            place,
            variant: ident(self.tcx.item_name(variant_did)),
            fields,
            replacements,
        })
    }

    // A tuple of references used only as a match subject need not store a
    // Blood mutable reference. Match structural snapshots and keep the first
    // place for the same deferred payload store as a single enum match.
    fn paired_enum_subject(
        &self,
        head: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::Tup([left, right]) = head.kind else {
            return None;
        };
        let (ty::Ref(_, dst, hir::Mutability::Mut), ty::Ref(_, src, hir::Mutability::Not)) =
            (self.check.expr_ty(left).kind(), self.check.expr_ty(right).kind())
        else {
            return None;
        };
        let def = dst.ty_adt_def()?;
        if self.in_closure
            || dst != src
            || !def.is_enum()
            || !def.did().is_local()
            || !dst.is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
            || !self.program.types.snapshot_cloneable_data(*dst)
            || self.program.types.borrowed(*dst)
        {
            return None;
        }
        for expr in [left, right] {
            let key = self.expr_local(expr)?;
            if !matches!(self.tcx.parent_hir_node(key), hir::Node::Param(_))
                || key.owner.def_id.to_def_id() != self.id
                || !self.fixed_local(expr)
                || self.check.expr_ty_adjusted(expr) != self.check.expr_ty(expr)
            {
                return None;
            }
        }
        Some((left, right))
    }

    // Restrict the shared side to a whole reference or a single borrowed
    // payload. Nested patterns may need extra guards or binding prologues.
    fn paired_enum_patterns(
        &self,
        arm: &'tcx hir::Arm<'tcx>,
    ) -> Option<(&'tcx Pat<'tcx>, &'tcx Pat<'tcx>)> {
        let PatKind::Tuple([dst, src], rest) = arm.pat.kind else {
            return None;
        };
        if rest.as_opt_usize().is_some() || arm.guard.is_some() {
            return None;
        }
        match (dst.kind, src.kind) {
            (
                PatKind::Binding(hir::BindingMode::NONE, _, _, None),
                PatKind::Binding(hir::BindingMode::NONE, _, _, None),
            ) => {}
            (PatKind::TupleStruct(..), PatKind::TupleStruct(_, [inner], dots))
                if dots.as_opt_usize().is_none()
                    && let PatKind::Binding(_, key, _, None) = inner.kind
                    && self.check.pat_binding_modes().get(key) == Some(&hir::BindingMode::REF)
                    && let E::MethodCall(_, _, [arg], _) = arm.body.kind
                    && self.expr_local(arg) == Some(key) => {}
            _ => return None,
        }
        Some((dst, src))
    }

    // A whole-value binding aliases the original destination. Only a direct
    // replacement whose RHS cannot access that alias may bypass writeback.
    fn paired_enum_replacement(
        &mut self,
        owner: &'tcx Expr<'tcx>,
        key: hir::HirId,
        body: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Assign(place, value, _) = body.kind else {
            return Err("paired enum replacement".into());
        };
        let mut scan = KeyUseScan {
            check: &self.check,
            key,
            found: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, value);
        if scan.found
            || !matches!(place.kind, E::Unary(UnOp::Deref, alias)
            if self.expr_local(alias) == Some(key))
        {
            return Err("paired enum alias".into());
        }
        let place = self.expr(owner)?;
        self.bindings.insert(key, place);
        let result = self.expr(body);
        self.bindings.remove(&key);
        result
    }

    // A dependency can observe the backing allocation of a slice, and a
    // failed call must leave the original buffer in the enum. Move out the
    // payload only for exhaustive, unguarded matches where every arm can
    // restore it, including the variants that need no processing.
    fn slice_payload_match(&self, head: &'tcx Expr<'tcx>, arms: &'tcx [hir::Arm<'tcx>]) -> bool {
        if !matches!(head.kind, E::Path(_))
            || !matches!(self.check.expr_ty(head).kind(), ty::Ref(_, _, hir::Mutability::Mut))
        {
            return false;
        }
        let mut has_call = false;
        for arm in arms {
            let PatKind::TupleStruct(_, [inner], dots) = arm.pat.kind else { return false };
            if arm.guard.is_some() || dots.as_opt_usize().is_some() {
                return false;
            }
            if matches!(inner.kind, PatKind::Wild) && matches!(arm.body.kind, E::Tup([])) {
                continue;
            }
            let Some(binding) = self.refmut_writeback(head, arm.pat, arm) else { return false };
            if binding.assignments.is_some() {
                return false;
            }
            let first = match arm.body.kind {
                E::Block(block, None) => match block.stmts.first().map(|s| s.kind) {
                    Some(StmtKind::Semi(call)) => call,
                    Some(StmtKind::Let(local)) => {
                        let Some(init) = local.init else { return false };
                        let E::Match(branch, _, MatchSource::TryDesugar(_)) = init.kind else { return false };
                        let E::Call(_, [call]) = branch.kind else { return false };
                        call
                    }
                    _ => return false,
                },
                _ => arm.body,
            };
            let E::Call(fun, [arg, ..]) = first.kind else { return false };
            let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else { return false };
            let E::MethodCall(_, receiver, [], _) = arg.kind else { return false };
            if id.is_local() || self.expr_local(receiver) != Some(binding.key)
                || !matches!(self.check.expr_ty_adjusted(arg).peel_refs().kind(), ty::Slice(_))
            {
                return false;
            }
            has_call = true;
        }
        has_call
    }

    // Every arm of a match on a whole `&mut` enum parameter puts its payload
    // back, so the payload can be moved out and in again. A copy would cost
    // the size of the payload and lose its spare capacity.
    fn owned_payload_match(&self, head: &'tcx Expr<'tcx>, arms: &'tcx [hir::Arm<'tcx>]) -> bool {
        let owner = match head.kind {
            E::Unary(UnOp::Deref, inner) if self.check.expr_adjustments(inner).is_empty() => inner,
            _ => head,
        };
        let Some(key) = self.expr_local(owner) else { return false };
        matches!(owner.kind, E::Path(_))
            && matches!(self.check.expr_ty(owner).kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && self.bindings.get(&key).is_none_or(|name| {
                name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_')
            })
            && !arms.is_empty()
            && arms.iter().all(|arm| {
                self.refmut_writeback(head, arm.pat, arm)
                    .is_some_and(|writeback| writeback.assignments.is_none())
            })
    }

    // Only the explicit Clone call may read this binding. Cloning the
    // payload again for a deferred writeback would change Vec capacity.
    fn payload_clone_pattern(
        &self,
        head: &'tcx Expr<'tcx>,
        arm: &'tcx hir::Arm<'tcx>,
    ) -> Option<String> {
        if arm.guard.is_some() || !self.fixed_local(head) {
            return None;
        }
        let binding = self.enum_payload(head, arm.pat)?;
        if !self.direct_payload(head, binding.key) || binding.key.owner.to_def_id() != self.id {
            return None;
        }
        let mut expr = arm.body;
        while let E::Call(fun, [first, ..]) = expr.kind
            && matches!(fun.kind, E::Path(_))
            && matches!(self.check.expr_ty(fun).kind(), ty::FnDef(..))
        {
            expr = first;
        }
        let E::MethodCall(_, receiver, [], _) = expr.kind else { return None };
        if self.expr_local(receiver) != Some(binding.key)
            || !Self::builtin_read(&self.check, receiver)
            || self.check.type_dependent_def_id(expr.hir_id) != self.tcx.lang_items().clone_fn()
            || self.check.expr_ty(expr) != self.check.expr_ty(receiver).peel_refs()
            || !crate::program::only_borrow_uses(
                self.tcx.hir_body_owned_by(self.id.expect_local()),
                binding.key,
                &HashSet::from([receiver.hir_id]),
            )
        {
            return None;
        }
        Some(format!(".{} {{ field0: {} }}", binding.variant, self.local_name(binding.key)))
    }

    fn refmut_writeback(
        &self,
        head: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
        arm: &'tcx hir::Arm<'tcx>,
    ) -> Option<Writeback<'tcx>> {
        if arm.guard.is_some() {
            return None;
        }
        let mut writeback = self.enum_payload(head, pat)?;
        let payload_ty = self
            .check
            .instantiate(self.check.node_type(writeback.key))
            .peel_refs();
        if payload_ty
            .ty_adt_def()
            .is_some_and(|def| def.is_struct() && def.did().is_local())
            && self.direct_payload(head, writeback.key)
        {
            let mut scan = PayloadUses::new(self, writeback.key);
            intravisit::Visitor::visit_expr(&mut scan, arm.body);
            if !scan.violation {
                writeback.assignments = Some(scan.writes);
                return Some(writeback);
            }
        }
        let mut scan = WritebackScan {
            check: &self.check,
            key: writeback.key,
            scrut: writeback.scrut,
            replacing_indices: false,
            allowed: HashSet::new(),
            violation: false,
        };
        // A unary local function can reborrow the entire payload for this
        // arm. A unit return and no other argument leave no caller storage
        // for the loan. Keep scanning the callee for uses of the owner.
        if let E::Call(fun, [arg]) = arm.body.kind
            && let E::Path(ref path) = arg.kind
            && self.check.qpath_res(path, arg.hir_id) == Res::Local(writeback.key)
            && Self::builtin_read(&self.check, arg)
            && let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind()
            && id.is_local()
            && self.check.expr_ty(arm.body).is_unit()
            && let sig = self.tcx.fn_sig(id)
                .instantiate(self.tcx, args.skip_binder())
                .skip_normalization()
            && let [input] = self.tcx.instantiate_bound_regions_with_erased(sig).inputs()
            && self.tcx.erase_and_anonymize_regions(*input)
                == self.tcx.erase_and_anonymize_regions(self.check.expr_ty(arg))
        {
            scan.allowed.insert(arg.hir_id);
        }
        <WritebackScan as intravisit::Visitor>::visit_expr(&mut scan, arm.body);
        (!scan.violation).then_some(writeback)
    }

    fn enum_payload(
        &self,
        head: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
    ) -> Option<Writeback<'tcx>> {
        let binding = self.enum_payload_place(head, pat)?;
        let payload = self.check.instantiate(self.check.node_type(binding.key)).peel_refs();
        self.program.types.cloneable_data(payload).then_some(binding)
    }

    fn enum_payload_place(
        &self,
        head: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
    ) -> Option<Writeback<'tcx>> {
        // When the function itself hands back a mutable slice view, matching
        // must borrow the original enum payload. A copy/writeback would sever
        // exactly the write-through connection the caller observes.
        if self
            .program
            .types
            .mutable_view_output(normalized_signature(self.tcx, self.key).ok()?.output())
        {
            return None;
        }
        let PatKind::TupleStruct(ref path, [inner], dots) = pat.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some() {
            return None;
        }
        let PatKind::Binding(_, key, _, None) = inner.kind else {
            return None;
        };
        if !matches!(
            self.check.instantiate(self.check.node_type(key)).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) {
            return None;
        }
        // A field of a local struct also names stable storage. Only follow
        // built-in references, never an overloaded deref or a computed place.
        let place = match head.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) => place,
            _ => head,
        };
        let mut root = place;
        loop {
            match root.kind {
                E::Unary(UnOp::Deref, inner)
                    if self.check.expr_ty(inner).is_ref()
                        && self.check.expr_adjustments(inner).is_empty() =>
                {
                    root = inner;
                }
                E::Field(base, _) => {
                    let ty = self.check.expr_ty(base).peel_refs();
                    let def = ty.ty_adt_def()?;
                    if self.check.expr_ty_adjusted(base).peel_refs() != ty
                        || !def.is_struct()
                        || !def.did().is_local()
                        || def.has_dtor(self.tcx)
                    {
                        return None;
                    }
                    root = base;
                }
                _ => break,
            }
        }
        let E::Path(ref head_path) = root.kind else {
            return None;
        };
        let Res::Local(scrut) = self.check.qpath_res(head_path, root.hir_id) else {
            return None;
        };
        let scrut_ty = self.check.expr_ty(head);
        let ty::Adt(adt, _) = scrut_ty.peel_refs().kind() else {
            return None;
        };
        if !adt.did().is_local() || !adt.is_enum() {
            return None;
        }
        let ctor = self.check.qpath_res(path, pat.hir_id).opt_def_id()?;
        let variant_did = self.tcx.parent(ctor);
        if self.tcx.def_kind(variant_did) != hir::def::DefKind::Variant {
            return None;
        }
        let variant = ident(self.tcx.item_name(variant_did));
        Some(Writeback {
            scrut,
            place,
            key,
            variant,
            assignments: None,
        })
    }

    fn direct_payload(&self, init: &'tcx Expr<'tcx>, key: hir::HirId) -> bool {
        self.check
            .expr_ty(init)
            .peel_refs()
            .ty_adt_def()
            .is_some_and(|def| !def.has_dtor(self.tcx))
            && self.check.pat_binding_modes().get(key) == Some(&hir::BindingMode::REF_MUT)
            && matches!(self.check.instantiate(self.check.node_type(key)).kind(), ty::Ref(_, inner, _) if !inner.is_ref())
    }

    // The borrow may end before the block does. A deferred store would
    // overwrite subsequent changes to the owner, including changes made by a
    // callback after the last use. Attach stores to actual assignments only.
    fn register_payload_stores(
        &mut self,
        assignments: Vec<hir::HirId>,
        owner: &str,
        enum_ty: &str,
        variant: &str,
        copy: &str,
    ) {
        let store = format!("{owner} = {enum_ty}.{variant} {{ field0: ({copy}).clone() }}");
        for place in assignments {
            self.payload_stores.insert(place, store.clone());
        }
    }

    fn register_option_stores(&mut self, writes: Vec<hir::HirId>, owner: &str, copy: &str) {
        let store = format!("{owner} = .Some(({copy}).clone())");
        for site in writes {
            self.payload_stores.insert(site, store.clone());
        }
    }

    // A local bound by Option::as_mut().unwrap() has the same write-through
    // contract as an if-let payload, but the borrow may end mid-block.
    fn let_unwrapped_payload(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, option, [], _) = init.kind else {
            return Ok(false);
        };
        let E::MethodCall(_, receiver, [], _) = option.kind else {
            return Ok(false);
        };
        if !self
            .check
            .type_dependent_def_id(init.hir_id)
            .is_some_and(|id| self.is_option_unwrap(id))
            || !self
                .check
                .type_dependent_def_id(option.hir_id)
                .is_some_and(|id| {
                    self.is_option_method(id) && self.tcx.item_name(id).as_str() == "as_mut"
                })
            || !self.builtin_projection(receiver)
        {
            return Ok(false);
        }
        let ty::Ref(_, item, hir::Mutability::Mut) = *self.check.expr_ty(init).kind() else {
            return Ok(false);
        };
        let types = &self.program.types;
        if self.check.expr_ty_adjusted(init) != self.check.expr_ty(init)
            || types.option_payload(self.check.expr_ty(receiver).peel_refs()) != Some(item)
            || !item.ty_adt_def().is_some_and(|def| {
                (def.did().is_local() && def.is_struct())
                    || self.tcx.is_diagnostic_item(sym::Vec, def.did())
            })
            || !types.snapshot_cloneable_data(item)
            || types.borrowed(item)
        {
            return Ok(false);
        }
        let mut scan = PayloadUses::new(self, key);
        intravisit::Visitor::visit_block(&mut scan, block);
        if scan.violation {
            return Err("unsafe Option::as_mut alias use".into());
        }
        let writes = scan.writes;
        let owner = self
            .exclusive_place(receiver, lines)?
            .ok_or("Option::as_mut receiver place")?;
        let source = self.unique_local(format!("baSource{}", key.local_id.as_u32()));
        let copy = self.local_name(key);
        self.register_option_stores(writes, &owner, &copy);
        lines.push(format!(
            "let {copy} = match {owner} {{ .Some({source}) => ({source}).clone(), .None => {{ assert false }} }}"
        ));
        self.bindings.insert(key, copy);
        Ok(true)
    }

    fn let_mut_payload(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        fallback: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(payload) = self.enum_payload(init, pat) else {
            return Ok(None);
        };
        if !self.direct_payload(init, payload.key) {
            return Ok(None);
        }
        let mut scan = PayloadUses::new(self, payload.key);
        intravisit::Visitor::visit_block(&mut scan, block);
        if scan.violation {
            return Ok(None);
        }
        let writes = scan.writes;
        let Some(owner) = self.exclusive_place(payload.place, &mut Vec::new())? else {
            return Ok(None);
        };
        let variant = payload.variant;
        let source = self.unique_local(format!("baSource{}", pat.hir_id.local_id.as_u32()));
        let copy = self.local_name(payload.key);
        let failure = self.statements(fallback)?;
        let name = self.ty(self.check.expr_ty(init).peel_refs())?;
        self.register_payload_stores(writes, &owner, &name, &variant, &copy);
        self.bindings.insert(payload.key, copy.clone());
        Ok(Some(format!(
            "let {copy} = match {owner} {{ .{variant} {{ field0: {source} }} => ({source}).clone(), _ => {failure} }}"
        )))
    }

    // A shared Blood view can survive a generic clone. The Copy witness
    // returns detached data and never dispatches a Rust Clone method.
    fn copy_witness(&self, ty: Ty<'tcx>) -> Code {
        let owner = self.tcx.lang_items().copy_trait().ok_or("Copy trait")?;
        self.propagated_refs
            .borrow_mut()
            .push(ty::TraitRef::new(self.tcx, owner, [ty]));
        Ok(crate::types::trait_name(self.tcx, owner))
    }

    // The length of the slice in "if let Some([..]) = values.get(A..B)".
    fn constant_get_len(&self, pat: &'tcx hir::Pat<'tcx>) -> Option<u128> {
        let hir::Node::Pat(outer) = self.tcx.parent_hir_node(pat.hir_id) else { return None };
        let PatKind::TupleStruct(_, [_], _) = outer.kind else { return None };
        let payload = match self.check.pat_ty(outer).kind() {
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => args.type_at(0),
            _ => return None,
        };
        if !matches!(payload.kind(), ty::Ref(_, _, hir::Mutability::Not)) {
            return None;
        }
        let hir::Node::Expr(owner) = self.tcx.parent_hir_node(outer.hir_id) else { return None };
        let E::Let(binding) = owner.kind else { return None };
        self.constant_get_range(binding.init)
    }

    fn constant_get_range(&self, init: &'tcx Expr<'tcx>) -> Option<u128> {
        let E::MethodCall(_, _, [range], _) = init.kind else { return None };
        if !self.inherent_slice_method(self.check.type_dependent_def_id(init.hir_id)?, &["get"]) {
            return None;
        }
        let E::Struct(_, [start, end], _) = range.kind else { return None };
        if !self.check.expr_ty(range).ty_adt_def()
            .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Range))
        {
            return None;
        }
        let literal = |e: &Expr<'_>| match e.kind {
            E::Lit(lit) => match lit.node {
                rustc_ast::LitKind::Int(value, _) => Some(value.get()),
                _ => None,
            },
            _ => None,
        };
        if start.ident.as_str() != "start" || end.ident.as_str() != "end" {
            return None;
        }
        literal(end.expr)?.checked_sub(literal(start.expr)?)
    }

    fn plain_copy_data(&self, ty: Ty<'tcx>) -> bool {
        self.plain_copy_data_at(ty, 0)
    }

    fn plain_copy_data_at(&self, ty: Ty<'tcx>, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => self.plain_copy_data_at(*inner, depth + 1),
            ty::Ref(..) => false,
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.plain_copy_data_at(field, depth + 1)),
            // Copy alone also admits Option<&Cell<_>>, whose value would
            // lose its connection to the original cell in a Blood tuple.
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.plain_copy_data_at(args.type_at(0), depth + 1)
            }
            ty::Array(inner, _) | ty::Slice(inner) => self.plain_copy_data_at(*inner, depth + 1),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                self.plain_copy_data_at(args.type_at(0), depth + 1)
            }
            // A local aggregate of plain fields duplicates bitwise without
            // observable aliasing, which is all destructuring a fresh tuple
            // does. Types with identity are unreachable: references are
            // rejected recursively above, interior mutability lives in
            // non-local types, and destructors or unions never lower here.
            ty::Adt(def, args)
                if def.did().is_local()
                    && !def.is_union()
                    && !def.has_dtor(self.tcx)
                    && args.len() as u32 <= 8 =>
            {
                def.all_fields().all(|field| {
                    let field_ty = self
                        .tcx
                        .type_of(field.did)
                        .instantiate(self.tcx, args)
                        .skip_normalization();
                    self.plain_copy_data_at(field_ty, depth + 1)
                })
            }
            ty::Adt(def, _) => {
                Some(def.did()) == self.tcx.lang_items().ordering_enum()
                    // PhantomData is a zero-sized marker with no payload,
                    // ownership, or drop effect for any type parameter.
                    || self.tcx.is_lang_item(def.did(), crate::LangItem::PhantomData)
                    || self.program.types.integer_range(ty)
            }
            ty::Param(_) | ty::Alias(..) => self.program.types.is_copy(ty),
            _ => ty.is_primitive() || ty.is_str(),
        }
    }

    // Copying a vector of shared references is exact only for immutable
    // concrete data. Copy generic parameters can still be instantiated with
    // references to interior mutability, whose shared updates a detached
    // snapshot would lose.
    fn immutable_reference_snapshot(&self, ty: Ty<'tcx>) -> bool {
        self.plain_copy_data(ty)
            && !ty.walk().any(|arg| {
                arg.as_type().is_some_and(|part| {
                    matches!(part.kind(), ty::Param(_) | ty::Alias(..))
                })
            })
    }

    // The handwritten propagation shape of serde's tri! macro:
    // `match e { Ok(v) => v, Err(err) => return Err(err) }` with no
    // conversion and no payload use beyond the identity arm.
    fn plain_propagation_match(&self, arms: &[hir::Arm<'tcx>]) -> bool {
        let binding_variant = |pat: &hir::Pat<'tcx>, want: &str| -> Option<rustc_span::symbol::Ident> {
            let names = match pat.kind {
                PatKind::TupleStruct(_, [inner], _) => {
                    if let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = inner.kind {
                        vec![name]
                    } else {
                        return None;
                    }
                }
                PatKind::Struct(_, fields, _) if fields.len() == 1 => {
                    if let PatKind::Binding(hir::BindingMode::NONE, _, name, None) = fields[0].pat.kind {
                        vec![name]
                    } else {
                        return None;
                    }
                }
                _ => return None,
            };
            let variant = match pat.kind {
                PatKind::TupleStruct(ref path, _, _) | PatKind::Struct(ref path, ..) => {
                    match self.check.qpath_res(path, pat.hir_id) {
                        Res::Def(_, id) => self.tcx.item_name(id).as_str().to_owned(),
                        _ => return None,
                    }
                }
                _ => return None,
            };
            if variant == want { names.into_iter().next() } else { None }
        };
        let bare_path = |expr: &hir::Expr<'tcx>, name: rustc_span::symbol::Ident| -> bool {
            let mut cursor = expr;
            while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
                cursor = inner;
            }
            if let E::Path(ref path) = cursor.kind
                && let Res::Local(_) = self.check.qpath_res(path, cursor.hir_id)
            {
                if let hir::QPath::Resolved(None, p) = path {
                    return p.segments.len() == 1 && p.segments[0].ident == name;
                }
            }
            false
        };
        let (ok_arm, err_arm) = (&arms[0], &arms[1]);
        let Some(ok_binding) = binding_variant(ok_arm.pat, "Ok") else {
            return false;
        };
        if !bare_path(ok_arm.body, ok_binding) {
            return false;
        }
        let Some(err_binding) = binding_variant(err_arm.pat, "Err") else {
            return false;
        };
        // The error arm must be exactly `return Err(err)` with the bare binding
        // as the constructor payload.
        let mut cursor = err_arm.body;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::Ret(Some(ret)) = cursor.kind else {
            return false;
        };
        let mut cursor = ret;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if let E::Call(fun, [payload]) = cursor.kind
            && let E::Path(ref path) = fun.kind
            && let Res::Def(_, id) = self.check.qpath_res(path, fun.hir_id)
            && self.tcx.item_name(id).as_str() == "Err"
        {
            return bare_path(payload, err_binding);
        }
        false
    }

    // At a direct binding the wrapper can borrow the caller's place in
    // situ. Resolve even default trait methods: an override may run code
    // before handing back the same reference.
    fn wrapper_reborrow_place(&self, init: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let (method, args, owner) = match init.kind {
            E::MethodCall(_, owner, [], _) => (
                self.check.type_dependent_def_id(init.hir_id)?,
                self.check.node_args(init.hir_id),
                owner,
            ),
            E::Call(fun, [owner]) if matches!(fun.kind, E::Path(..)) => {
                let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else { return None };
                if !matches!(self.tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
                    return None;
                }
                (id, args.skip_binder(), owner)
            }
            _ => return None,
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let target = ty::Instance::try_resolve(self.tcx, env, method, args).ok()??;
        let ty::InstanceKind::Item(id) = target.def else { return None };
        let function = self.program.functions.get(&Key::original(id))?;
        let inner = crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(init))?;
        if !function.wrapper_reborrow || function.todo.is_some()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
            || !matches!(*self.check.expr_ty_adjusted(owner).kind(),
                ty::Ref(_, ty, hir::Mutability::Mut) if ty == inner)
        {
            return None;
        }
        let place = match owner.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place)
                if self.check.expr_adjustments(place).is_empty() => place,
            _ => owner,
        };
        (self.expr_local(place).is_some() && self.check.expr_ty(place).peel_refs() == inner)
            .then_some(place)
    }

    // A loan wrapper may only flow into a loan position: a direct call
    // argument, a method receiver or a reference erasure on the way there.
    // Stored, duplicated or returned copies would freeze the borrow, so every
    // other parent is a hard error.
    fn loan_wrapper_position_allowed(&self, hir_id: hir::HirId) -> bool {
        let mut child = hir_id;
        let mut node = self.tcx.hir_parent_iter(hir_id);
        let mut hops = 0;
        while hops < 3 {
            let Some((_, parent)) = node.next() else { break };
            match parent {
                hir::Node::Expr(parent_expr) => match parent_expr.kind {
                    // Only the receiver of a method call is an exact loan
                    // position: a consuming-self method passes the referent
                    // through Blood's writeback parameter. Other call
                    // arguments could be stored or duplicated inside the
                    // callee — `vec.push(Wrap { .. })` freezes the borrow in a
                    // container — so they stay a todo like any other escape.
                    E::MethodCall(_, receiver, ..) if receiver.hir_id == child => return true,
                    E::Unary(hir::UnOp::Deref, inner) | E::AddrOf(_, _, inner) | E::DropTemps(inner) | E::Use(inner, _)
                        if inner.hir_id == child =>
                    {
                        child = parent_expr.hir_id;
                        hops += 1;
                        continue;
                    }
                    _ => break,
                },
                hir::Node::LetStmt(_) => return true,
                _ => break,
            }
        }
        false
    }

    // Uses of a loan wrapper alias are only exact where the borrow keeps
    // moving as a value: method receivers (the writeback parameter passes it
    // through), direct arguments of local functions whose parameter is itself
    // a wrapper, field accesses that are not reassigned, and re-aliasing
    // `let` bindings. Everything else — tuples, enums, containers, returns,
    // assignments to the wrapper or its field — freezes or duplicates the
    // borrow, so it is a todo.
    fn loan_wrapper_use_allowed(&self, hir_id: hir::HirId) -> bool {
        let mut child = hir_id;
        let mut nodes = self.tcx.hir_parent_iter(hir_id);
        let mut hops = 0;
        while hops < 3 {
            let Some((_, parent)) = nodes.next() else { break };
            match parent {
                hir::Node::Expr(parent_expr) => match parent_expr.kind {
                    E::MethodCall(_, receiver, ..) if receiver.hir_id == child => return true,
                    E::Field(base, _) if base.hir_id == child => {
                        // `*w.r = value` writes through the loan, which is the
                        // wrapper's purpose; `w.r = place` instead reseats the
                        // borrow, which the transparent representation cannot
                        // follow.
                        let mut grands = self.tcx.hir_parent_iter(parent_expr.hir_id);
                        if let Some((_, grand)) = grands.next()
                            && let hir::Node::Expr(grand_expr) = grand
                            && let E::Assign(lhs, ..) = grand_expr.kind
                            && lhs.hir_id == parent_expr.hir_id
                        {
                            return false;
                        }
                        // `Some(w.r)` stores the loan like `Some(w)` does.
                        if let Some((_, hir::Node::Expr(grand_expr))) =
                            self.tcx.hir_parent_iter(parent_expr.hir_id).next()
                        {
                            return match grand_expr.kind {
                                E::Tup(_) | E::Array(_) | E::Struct(..) | E::Closure(_) => false,
                                E::Call(fun, _) => !matches!(fun.kind, E::Path(ref path)
                                    if matches!(self.check.qpath_res(path, fun.hir_id),
                                        Res::Def(hir::def::DefKind::Ctor(..), _))),
                                _ => true,
                            };
                        }
                        return true;
                    }
                    E::Call(fun, args) if args.iter().any(|arg| arg.hir_id == child) => {
                        let index = args.iter().position(|arg| arg.hir_id == child).unwrap_or(0);
                        if let E::Path(ref path) = fun.kind
                            && let Res::Def(_, def) = self.check.qpath_res(path, fun.hir_id)
                            && def.is_local()
                        {
                            let sig = self.tcx.fn_sig(def).instantiate_identity().skip_binder();
                            if let Some(input) = sig.inputs().get(index)
                                && crate::types::loan_wrapper_inner(self.tcx, *input).is_some()
                            {
                                return true;
                            }
                        }
                        return false;
                    }
                    E::Unary(hir::UnOp::Deref, inner) | E::DropTemps(inner) | E::Use(inner, _)
                        if inner.hir_id == child =>
                    {
                        child = parent_expr.hir_id;
                        hops += 1;
                        continue;
                    }
                    _ => break,
                },
                hir::Node::LetStmt(local) => {
                    return local.init.is_some_and(|init| init.hir_id == child);
                }
                _ => break,
            }
        }
        false
    }

    fn take_pattern_guards(&self) -> Vec<String> {
        std::mem::take(&mut *self.pattern_guards.borrow_mut())
    }

    fn partial_cmp_instance(
        &self,
        operator: hir::HirId,
        ty: Ty<'tcx>,
    ) -> Option<ty::Instance<'tcx>> {
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(operator)?;
        let tr = tcx.trait_of_assoc(method)?;
        if !tcx.is_diagnostic_item(rustc_span::sym::PartialOrd, tr) {
            return None;
        }
        let partial_cmp = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "partial_cmp")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let args = tcx.mk_args(&[ty.into(), ty.into()]);
        ty::Instance::try_resolve(tcx, env, partial_cmp.def_id, args).ok()?
    }

    fn derived_partial_ord(&self, operator: hir::HirId, ty: Ty<'tcx>) -> bool {
        self.partial_cmp_instance(operator, ty)
            .and_then(|instance| self.tcx.impl_of_assoc(instance.def_id()))
            .is_some_and(|imp| {
                let tcx = self.tcx;
                tcx.get_diagnostic_item(sym::PartialOrd)
                    .is_some_and(|tr| builtin_derived_impl(tcx, imp, tr, sym::PartialOrd))
            })
    }

    fn eq_method(&self, method: DefId) -> Option<DefId> {
        let owner = self.tcx.trait_of_assoc(method)?;
        self.tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "eq")
            .map(|item| item.def_id)
    }

    // The standard shared-reference impl forwards both eq and ne. Resolve
    // the same method on the referent, including a user override of ne.
    fn local_equality(
        &self,
        method: DefId,
        mut left: Ty<'tcx>,
        mut right: Ty<'tcx>,
        unequal: bool,
    ) -> Option<(Key<'tcx>, bool)> {
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        loop {
            let args = tcx.mk_args(&[left.into(), right.into()]);
            let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
            let target = instance.def_id();
            if target.is_local() {
                return Some((self.call_key(target, instance.args).ok()?, false));
            }
            // Only the actual trait default is equivalent to !eq.
            if unequal && target == method {
                let (target, types) = self.resolved(self.eq_method(method)?, args);
                if !target.is_local() {
                    return None;
                }
                return Some((self.call_key(target, types).ok()?, true));
            }
            let (ty::Ref(_, lhs, hir::Mutability::Not), ty::Ref(_, rhs, hir::Mutability::Not)) =
                (*left.kind(), *right.kind())
            else {
                return None;
            };
            if target.krate != method.krate || tcx.impl_of_assoc(target).is_none() {
                return None;
            }
            left = lhs;
            right = rhs;
        }
    }

    // Option compares two Some payloads with eq, even for Option::ne.
    // Keep a handwritten implementation as a real call in that match arm.
    fn option_payload_equality(
        &mut self,
        operator: hir::HirId,
        ty: Ty<'tcx>,
        operands: &[&'tcx Expr<'tcx>],
        left: &str,
        right: &str,
    ) -> Option<Code> {
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
            return None;
        }
        let method = self.eq_method(self.check.type_dependent_def_id(operator)?)?;
        if let Some(param) = crate::program::option_ref_copy_param(self.tcx, ty) {
            let owner = self.bound_trait(method, param)?;
            self.operations.push(Operation {
                owner,
                method,
                name: "eq".into(),
                declaration: "fn eq(arg0: Self, arg1: Self) -> bool".into(),
                result: "bool".into(),
                arg_count: 2,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
            let name = crate::types::trait_name(self.tcx, owner);
            return Some(Ok(format!("{name}.eq({left}, {right})")));
        }
        let payload = args.type_at(0);
        let inner = payload.peel_refs();
        if !inner.is_adt()
            || inner.is_structural_eq_shallow(self.tcx)
            || !self.program.types.is_copy(inner)
        {
            return None;
        }
        let (key, _) = self.local_equality(method, payload, payload, false)?;
        if let Some(function) = self.program.functions.get(&key)
            && (!function.effects.mutable.is_empty() || !function.owned.is_empty())
        {
            return None;
        }
        Some(self.invoke_instantiated(key, operands, None, None, Some(&[left, right]), None))
    }

    // Blood compares these representations by value. Check every leaf so that
    // an enclosing container cannot mask a custom Rust PartialEq implementation.
    fn native_equality(&self, elem: Ty<'tcx>) -> bool {
        match elem.kind() {
            ty::Tuple(fields) => {
                !fields.is_empty() && fields.iter().all(|field| self.native_equality(field))
            }
            ty::Ref(_, inner, hir::Mutability::Not) => self.native_equality(*inner),
            ty::Array(inner, _) | ty::Slice(inner) => self.native_equality(*inner),
            ty::Adt(def, args)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    || self.tcx.is_diagnostic_item(sym::Vec, def.did()) =>
            {
                self.native_equality(args.type_at(0))
            }
            ty::Adt(def, _) => {
                self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || self.program.types.shared_text(elem)
            }
            _ => {
                elem.is_numeric() && !wide_int(elem)
                    || elem.is_bool()
                    || elem.is_char()
                    || elem.is_str()
            }
        }
    }

    // The inherited Read::by_ref and Write::by_ref return their receiver.
    // An impl in this crate could override them, so rule that out first.
    pub(super) fn inherited_by_ref(&self, call: &Expr<'tcx>, receiver: &Expr<'tcx>) -> bool {
        let tcx = self.tcx;
        let Some(method) = self.check.type_dependent_def_id(call.hir_id) else { return false };
        let Some(owner) = tcx.trait_of_assoc(method) else { return false };
        (crate::program::is_io_read(tcx, owner) || tcx.def_path_str(owner) == "std::io::Write")
            && tcx.item_name(method).as_str() == "by_ref"
            && matches!(self.check.node_args(call.hir_id).type_at(0).kind(), ty::Param(_))
            && self.check.expr_ty_adjusted(receiver) == self.check.expr_ty(call)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            && tcx.all_local_trait_impls(()).get(&owner).into_iter().flatten().all(|&imp| {
                tcx.associated_items(imp)
                    .in_definition_order()
                    .all(|item| item.name().as_str() != "by_ref")
            })
    }

    // Handle sequences at the operator boundary. Recursively expanding a
    // Vec field here would never terminate for a tree with Vec<Self>.
    // Resolve the equality implementation rustc selects for one element type.
    // Primitive/textual leaves use Blood's native value equality; local impls
    // (derived or handwritten) are invoked so overrides and float semantics
    // stay exactly the Rust ones.
    fn typed_equality_test(
        &mut self,
        operands: &[&'tcx Expr<'tcx>],
        ty: Ty<'tcx>,
        left: &str,
        right: &str,
    ) -> Result<String, String> {
        // Slices ask their elements for ne, which an impl can override.
        if self.native_equality(ty) {
            return Ok(format!("({left} == {right})"));
        }
        let tcx = self.tcx;
        let partial_eq = tcx
            .lang_items()
            .get(crate::LangItem::PartialEq)
            .ok_or("PartialEq trait")?;
        let method = tcx
            .associated_items(partial_eq)
            .in_definition_order()
            .find(|item| item.name().as_str() == "ne")
            .map(|item| item.def_id)
            .ok_or("PartialEq::ne")?;
        if let ty::Param(_) = ty.peel_refs().kind()
            && let Some(owner) = self.bound_trait(method, ty)
        {
            self.operations.push(Operation {
                owner,
                method,
                name: "ne".into(),
                declaration: "fn ne(arg0: Self, arg1: Self) -> bool".into(),
                result: "bool".into(),
                arg_count: 2,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
            let name = crate::types::trait_name(self.tcx, owner);
            return Ok(format!("!({name}.ne({left}, {right}))"));
        }
        let Some((key, negate)) = self.local_equality(method, ty, ty, true) else {
            return Err("equality element implementation".into());
        };
        let call = self.invoke_instantiated(key, operands, None, None, Some(&[left, right]), None)?;
        Ok(if negate { call } else { format!("!({call})") })
    }

    // Lower Vec equality at the operator boundary. Recursively expanding the
    // elements structurally would not terminate for Vec<Self>, while resolving
    // the element implementation preserves handwritten PartialEq exactly.
    fn vec_operator_equality(
        &mut self,
        operator: hir::HirId,
        x: &'tcx Expr<'tcx>,
        y: &'tcx Expr<'tcx>,
        vector: Ty<'tcx>,
        unequal: bool,
    ) -> Result<Option<String>, String> {
        let (elem, array) = match *vector.peel_refs().kind() {
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                (args.type_at(0), false)
            }
            ty::Array(elem, _)
                if matches!(elem.kind(), ty::Param(_))
                    && self.check.expr_ty(y).peel_refs() == vector.peel_refs() =>
            {
                (elem, true)
            }
            _ => return Ok(None),
        };
        // The operator loop only reads elements. Keep the existing inert-data
        // restriction as a conservative proof until non-Copy generic witnesses
        // are represented without the legacy Copy fallback.
        let Some(clone_method) = self.tcx.lang_items().clone_fn() else {
            return Err("Clone::clone".into());
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let unproven_generic_copy = matches!(elem.kind(), ty::Param(_) | ty::Alias(..))
            && !self.tcx.type_is_copy_modulo_regions(env, elem);
        if array {
            // The operands are read through views, so nothing is copied.
        } else if unproven_generic_copy
            || !self.program.types.cloneable_data(elem)
            || self.handwritten_clone_in_tree(elem, clone_method, 0, &mut HashSet::new())
        {
            return Err("vector equality element is not clone-inert".into());
        }
        let suffix = operator.local_id.as_u32();
        let left = self.unique_local(format!("baVecEqL{suffix}"));
        let right = self.unique_local(format!("baVecEqR{suffix}"));
        let at = self.unique_local(format!("baVecEqAt{suffix}"));
        let equal = self.unique_local(format!("baVecEq{suffix}"));
        let same = self.unique_local(format!("baVecEqSame{suffix}"));
        let vector_ty = if array {
            format!("[{}]", self.ty(elem)?)
        } else {
            self.ty(vector.peel_refs())?
        };
        let left_item = format!("{left}[{at}]");
        let right_item = format!("{right}[{at}]");
        let item_test = self.typed_equality_test(&[x, y], elem, &left_item, &right_item)?;
        let body = block(&[
            format!("let {left}: {vector_ty} = {}", self.expr(x)?),
            format!("let {right}: {vector_ty} = {}", self.expr(y)?),
            format!("let {equal}: bool = {left}.len() == {right}.len()"),
            format!("let {at}: u64 = 0"),
            format!(
                "while {equal} && {at} < {left}.len() {}",
                block(&[
                    format!("let {same}: bool = {item_test}"),
                    format!("if !{same} {{ {equal} = false }}"),
                    format!("{at} += 1"),
                ])
            ),
            if unequal {
                format!("!({equal})")
            } else {
                equal.clone()
            },
        ]);
        Ok(Some(body))
    }

    // Resolve a handwritten PartialEq implementation for a leaf type.
    // PartialEq receives shared references in Rust, so Blood's default read
    // passing uses the existing values without copying them. Derived
    // implementations are deliberately left to the structural walker.
    fn handwritten_equality(
        &mut self,
        left: &str,
        ty: Ty<'tcx>,
        right: &str,
        operation: &str,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some(partial_eq) = tcx.lang_items().get(crate::LangItem::PartialEq) else {
            return Ok(None);
        };
        let Some(method) = tcx
            .associated_items(partial_eq)
            .in_definition_order()
            .find(|item| item.name().as_str() == operation)
            .map(|item| item.def_id)
        else {
            return Ok(None);
        };
        let args = tcx.mk_args(&[ty.into(), ty.into()]);
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, env, method, args) else {
            return Ok(None);
        };
        let target = instance.def_id();
        if target == method || !target.is_local() {
            return Ok(None);
        }
        let Some(imp) = tcx.impl_of_assoc(target) else {
            return Ok(None);
        };
        let trait_impl = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization()
            .def_id;
        if tcx.is_lang_item(trait_impl, crate::LangItem::PartialEq)
            && builtin_derived_impl(tcx, imp, trait_impl, sym::PartialEq)
        {
            return Ok(None);
        }
        let Some(clone_method) = tcx.lang_items().clone_fn() else {
            return Err("Clone::clone".into());
        };
        if !self.program.types.cloneable_data(ty)
            || self.handwritten_clone_in_tree(ty, clone_method, 0, &mut HashSet::new())
        {
            return Err("equality data is not clone-inert".into());
        }
        let key = self.call_key(target, instance.args)?;
        if self.program.functions[&key].todo.is_some() {
            return Err("handwritten equality implementation".into());
        }
        let name = self.program.functions[&key].name.clone();
        self.calls.push(crate::program::Call {
            target: key,
            handles_error: false,
            origins: vec![None],
        });
        Ok(Some(format!("{name}({left}, {right})")))
    }

    // Slices and tuples ask their elements for ne, which an impl can
    // override. A default ne is !eq and needs no separate call.
    fn sequence_element_equality(
        &mut self,
        left: &str,
        elem: Ty<'tcx>,
        right: &str,
    ) -> Result<Vec<String>, String> {
        if elem.is_adt() && let Some(unequal) = self.handwritten_equality(left, elem, right, "ne")? {
            return Ok(vec![format!("!({unequal})")]);
        }
        if let ty::Tuple(fields) = elem.kind() {
            for field in fields.iter() {
                if field.peel_refs().is_adt()
                    && self.handwritten_equality(left, field.peel_refs(), right, "ne")?.is_some()
                {
                    return Err("overridden ne in a sequence tuple".into());
                }
            }
        }
        self.structural_equality(left, elem, right)
    }

    fn structural_comparison(
        &mut self,
        left: &str,
        ty: Ty<'tcx>,
        right: &str,
    ) -> Result<(String, String), String> {
        let element = match ty.kind() {
            ty::Slice(elem) | ty::Array(elem, _) => Some(*elem),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                Some(args.type_at(0))
            }
            _ => None,
        };
        let Some(elem) = element else {
            let tests = self.structural_equality(left, ty, right)?;
            let equal = if tests.is_empty() {
                "true".into()
            } else {
                tests.join(" && ")
            };
            return Ok((self.ty(ty)?, equal));
        };
        // A slice view keeps both operands readable even if they alias.
        let view = format!("[{}]", self.ty(elem)?);
        let index = self.unique_local("baEqIndex".into());
        let equal = self.unique_local("baEqSame".into());
        let tests = self.sequence_element_equality(
            &format!("{left}[{index}]"),
            elem,
            &format!("{right}[{index}]"),
        )?;
        let length = format!("{left}.len() == {right}.len()");
        if tests.is_empty() {
            return Ok((view, length));
        }
        let compare = tests.join(" && ");
        let result = block(&[
            format!("let {equal} = {length}"),
            format!(
                "if {equal} {{ for {index} in 0u64..{left}.len() {{ if !({compare}) {{ {equal} = false; break }} }} }}"
            ),
            equal,
        ]);
        Ok((view, result))
    }

    fn structural_equality(
        &mut self,
        left: &str,
        ty: Ty<'tcx>,
        right: &str,
    ) -> Result<Vec<String>, String> {
        if wide_int(ty) {
            return Ok(vec![
                format!("({left}).0 == ({right}).0"),
                format!("({left}).1 == ({right}).1"),
            ]);
        }
        if self.native_equality(ty) {
            return Ok(vec![format!("{left} == {right}")]);
        }
        if let ty::Tuple(fields) = ty.kind() {
            let mut tests = Vec::new();
            for (index, field) in fields.iter().enumerate() {
                let name = if fields.len() == 1 {
                    "field0".to_owned()
                } else {
                    index.to_string()
                };
                tests.extend(self.structural_equality(
                    &format!("({left}).{name}"),
                    field,
                    &format!("({right}).{name}"),
                )?);
            }
            return Ok(tests);
        }
        let ty::Adt(def, args) = ty.kind() else {
            return Err("constant pattern type".into());
        };
        // A fieldless enum terminates the descent even inside a Vec field.
        // Its own structural marker is checked by the element comparison.
        if self.tcx.is_diagnostic_item(sym::Vec, def.did())
            && let Some(elem) = args.type_at(0).ty_adt_def()
            && elem.is_enum()
            && elem.all_fields().next().is_none()
        {
            let (_, test) = self.structural_comparison(left, ty, right)?;
            return Ok(vec![format!("({test})")]);
        }
        if !ty.is_structural_eq_shallow(self.tcx)
            && let Some(custom) = self.handwritten_equality(left, ty, right, "eq")?
        {
            return Ok(vec![custom]);
        }
        // Option has a library PartialEq implementation. For user types the
        // shallow structural marker certifies derive only at this level.
        let option = self.tcx.is_lang_item(def.did(), crate::LangItem::Option);
        if def.has_dtor(self.tcx) || !(option || ty.is_structural_eq_shallow(self.tcx)) {
            return Err("constant pattern type".into());
        }
        // External ADTs may instead use an erased or built-in representation
        // (for example, Range is a tuple). Only project declared fields.
        if !option && !def.did().is_local() {
            let name = self.program.types.external_type(def.did())?;
            if self.ty(ty)?.split('<').next() != Some(name.as_str()) {
                return Err("constant pattern type".into());
            }
        }
        if def.is_enum() {
            let mut arms = Vec::new();
            for variant in def.variants() {
                let mut lhs = Vec::new();
                let mut rhs = Vec::new();
                let mut tests = Vec::new();
                for (index, field) in variant.fields.iter().enumerate() {
                    let field_ty = field.ty(self.tcx, args).skip_normalization();
                    let a = self.unique_local(format!("baFieldL{index}"));
                    let b = self.unique_local(format!("baFieldR{index}"));
                    tests.extend(self.structural_equality(&a, field_ty, &b)?);
                    let name = ident(field.name);
                    lhs.push(if option { a } else { format!("{name}: {a}") });
                    rhs.push(if option { b } else { format!("{name}: {b}") });
                }
                let pattern = |fields: Vec<String>| {
                    let name = ident(variant.name);
                    if fields.is_empty() {
                        format!(".{name}")
                    } else if option {
                        format!(".{name}({})", fields[0])
                    } else {
                        format!(".{name} {{ {} }}", fields.join(", "))
                    }
                };
                let equal = if tests.is_empty() {
                    "true".to_owned()
                } else {
                    tests.join(" && ")
                };
                arms.push(format!("({}, {}) => {equal}", pattern(lhs), pattern(rhs)));
            }
            if arms.is_empty() {
                return Err("structural equality of an empty enum".into());
            }
            // Only distinct variants can miss every diagonal pair.
            if def.variants().len() > 1 {
                arms.push("_ => false".into());
            }
            return Ok(vec![format!(
                "(match ({left}, {right}) {{ {} }})",
                arms.join(", ")
            )]);
        }
        if !def.is_struct() {
            return Err("constant pattern type".into());
        }
        let mut tests = Vec::new();
        for field in def.all_fields() {
            let field_ty = field.ty(self.tcx, args).skip_normalization();
            let name = ident(field.name);
            tests.extend(self.structural_equality(
                &format!("({left}).{name}"),
                field_ty,
                &format!("({right}).{name}"),
            )?);
        }
        Ok(tests)
    }

    // Test guards only after the pattern matches. A flag keeps the emitted
    // code linear in the number of arms and leaves break and continue bound
    // to the enclosing Rust loop.
    fn guarded_unit_match(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
        subject: &str,
    ) -> Result<Option<String>, String> {
        fn simple_pattern(pat: &hir::Pat<'_>) -> bool {
            match pat.kind {
                PatKind::Wild | PatKind::Expr(_) => true,
                PatKind::Binding(
                    hir::BindingMode::NONE | hir::BindingMode::REF,
                    _,
                    _,
                    None,
                ) => true,
                PatKind::Ref(inner, ..) => simple_pattern(inner),
                PatKind::Tuple(parts, rest)
                    if rest.as_opt_usize().is_none() =>
                {
                    parts.iter().all(simple_pattern)
                }
                PatKind::TupleStruct(_, parts, rest)
                    if rest.as_opt_usize().is_none() =>
                {
                    parts.iter().all(simple_pattern)
                }
                _ => false,
            }
        }

        let Some((last, earlier)) = arms.split_last() else {
            return Ok(None);
        };
        if last.guard.is_some()
            || !self.irrefutable_tuple_pattern(last.pat)
            || earlier.iter().any(|arm| self.irrefutable_tuple_pattern(arm.pat))
        {
            return Ok(None);
        }
        let effectful_guard = arms.iter().any(|arm| {
            arm.guard.is_some_and(|guard| {
                let mut scan = GuardBodyScan::new(&self.check);
                <GuardBodyScan as intravisit::Visitor>::visit_expr(&mut scan, guard);
                scan.effect
            })
        });
        let head_ty = self.check.expr_ty(head);
        if !effectful_guard
            || !self.program.types.snapshot_cloneable_data(head_ty)
            || !self.tcx.lang_items().clone_fn().is_some_and(|method| {
                !self.handwritten_clone_in_tree(head_ty, method, 0, &mut HashSet::new())
            })
        {
            return Ok(None);
        }
        for arm in arms {
            if !simple_pattern(arm.pat)
                || matches!(arm.guard.map(|g| g.kind), Some(E::Let(_)))
                || self.slice_pattern_plan(arm.pat)?.is_some()
                || !self.mutable_pattern_rebinds(arm.pat)?.is_empty()
            {
                return Ok(None);
            }
        }
        let serial = head.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baGuardedSubject{serial}"));
        let done = self.unique_local(format!("baMatched{serial}"));
        let ty = self.ty(head_ty)?;
        let mut lines = vec![
            format!("let {value}: {ty} = {subject}"),
            format!("let {done}: bool = false"),
        ];
        for arm in arms {
            let mut pattern = self.arm_pattern(arm.pat)?;
            let implicit = self.take_pattern_guards();
            if !implicit.is_empty() {
                pattern = format!("{pattern} if ({})", implicit.join(" && "));
            }
            let guard = arm.guard.map(|g| self.expr(g)).transpose()?;
            let body = self.direct_value(arm.body)?;
            let action = if self.irrefutable_tuple_pattern(arm.pat) {
                format!("match {value} {{ {pattern} => {body} }}")
            } else {
                let selected = block(&[format!("{done} = true"), body]);
                let guarded = match guard {
                    Some(test) => format!("if ({test}) {selected}"),
                    None => selected,
                };
                format!("match ({value}).clone() {{ {pattern} => {guarded}, _ => () }}")
            };
            lines.push(format!("if !{done} {{ {action} }}"));
        }
        Ok(Some(block(&lines)))
    }

    fn irrefutable_tuple_pattern(&self, pat: &'tcx Pat<'tcx>) -> bool {
        match pat.kind {
            PatKind::Tuple(fields, rest) => {
                rest.as_opt_usize().is_none()
                    && fields
                        .iter()
                        .all(|field| self.irrefutable_tuple_pattern(field))
            }
            PatKind::Ref(inner, ..) => self.irrefutable_tuple_pattern(inner),
            PatKind::Binding(_, _, _, None) | PatKind::Wild => true,
            _ => false,
        }
    }

    // A translated iterator can return a deep snapshot of its shared item.
    // Destructuring it after a match is safe only if every returning arm
    // forwards that exact payload and its owned layout needs no conversion.
    fn matched_snapshot(&self, init: &'tcx Expr<'tcx>) -> bool {
        let E::Match(head, arms, MatchSource::Normal) = init.kind else {
            return false;
        };
        let E::MethodCall(_, _, [], _) = head.kind else {
            return false;
        };
        let Some(method) = self.check.type_dependent_def_id(head.hir_id) else {
            return false;
        };
        if !self.tcx.is_lang_item(method, crate::LangItem::IteratorNext) {
            return false;
        }
        let (id, args) = self.resolved(method, self.check.node_args(head.hir_id));
        let Ok(key) = self.call_key(id, args) else {
            return false;
        };
        let Some(function) = self.program.functions.get(&key) else {
            return false;
        };
        let types = &self.program.types;
        let item = self.check.expr_ty(init);
        let ty::Tuple(fields) = item.kind() else {
            return false;
        };
        if !function.snapshot_text
            || !fields.iter().all(|field| {
                matches!(field.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if self.shared_tuple_element(*inner))
            })
            || !types.snapshot_borrowed_output(item)
            || !matches!((types.snapshot_type(item), types.signature_type(item)),
                (Ok(owned), Ok(binding)) if owned == binding)
            || !self.check.expr_adjustments(init).is_empty()
        {
            return false;
        }
        arms.iter().all(|arm| {
            self.check.expr_ty(arm.body).is_never()
                || (arm.guard.is_none()
                    && self.check.expr_adjustments(arm.body).is_empty()
                    && matches!(arm.body.kind, E::Path(ref path)
                        if matches!(self.check.qpath_res(path, arm.body.hir_id),
                            Res::Local(key) if self.some_binding(arm.pat) == Some(key))))
        })
    }

    fn tuple_binding(&mut self, pat: &'tcx Pat<'tcx>, input_snapshot: bool) -> Code {
        let ty = self.check.pat_ty(pat);
        if !self.plain_copy_data(ty)
            && !self.program.types.owned_text(ty)
            && !(input_snapshot && self.program.types.snapshot_borrowed_data(ty))
            && self.program.types.borrowed(ty)
        {
            return Err("non-scalar tuple binding".into());
        }
        match pat.kind {
            PatKind::Tuple([], rest) if rest.as_opt_usize().is_none() => Ok("()".into()),
            PatKind::Tuple([field], rest) if rest.as_opt_usize().is_none() => Ok(format!(
                "BaTuple1 {{ field0: {} }}",
                self.tuple_binding(field, input_snapshot)?
            )),
            PatKind::Tuple(fields, rest) if fields.len() >= 2 && rest.as_opt_usize().is_none() => {
                let fields = fields
                    .iter()
                    .map(|field| self.tuple_binding(field, input_snapshot))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            PatKind::TupleStruct(ref path, parts, dots) => {
                let constructor = self
                    .check
                    .qpath_res(path, pat.hir_id)
                    .opt_def_id()
                    .ok_or("tuple struct constructor")?;
                let parent = self.tcx.parent(constructor);
                if self.tcx.def_kind(parent) == hir::def::DefKind::Variant
                    || dots.as_opt_usize().is_some()
                {
                    return Err("tuple struct binding".into());
                }
                let fields = &self.tcx.adt_def(parent).non_enum_variant().fields;
                if parts.len() != fields.len() {
                    return Err("tuple struct binding arity".into());
                }
                let constructor = if parent.is_local() {
                    self.program.types.name(parent)?
                } else {
                    self.program.types.external_name(parent)
                };
                let fields = parts
                    .iter()
                    .enumerate()
                    .map(|(index, part)| {
                        self.tuple_binding(part, input_snapshot)
                            .map(|part| format!("field{index}: {part}"))
                    })
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("{constructor} {{ {} }}", fields.join(", ")))
            }
            PatKind::Ref(inner, ..) => self.tuple_binding(inner, input_snapshot),
            PatKind::Binding(hir::BindingMode::MUT, key, _, None)
                if !self.check.pat_ty(pat).is_ref() =>
            {
                Ok(self.local_name(key))
            }
            PatKind::Binding(hir::BindingMode::REF, key, _, None) => Ok(self.local_name(key)),
            PatKind::Binding(hir::BindingMode::NONE, ..) | PatKind::Wild => self.pattern(pat),
            _ => Err("tuple binding".into()),
        }
    }

    // Avoid erasing user-defined deref or index operations when projecting
    // a binding directly from the original place.
    fn builtin_projection(&self, expr: &'tcx Expr<'tcx>) -> bool {
        match expr.kind {
            E::Path(_) => self.place_root(expr).is_some(),
            E::Field(base, _) => {
                self.check.expr_ty_adjusted(base).peel_refs()
                    == self.check.expr_ty(base).peel_refs()
                    && self.builtin_projection(base)
            }
            E::Index(base, index, _) => {
                self.builtin_index(base, index) && self.builtin_projection(base)
            }
            _ => false,
        }
    }

    fn shared_tuple_element(&self, ty: Ty<'tcx>) -> bool {
        !ty.is_ref()
            && ty.is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
            && self.program.types.cloneable_data(ty)
    }

    // For (&a, &b) each element can have a different owner. Evaluate
    // indices and bounds checks once in tuple order, including wildcards.
    fn tuple_of_borrows(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let (PatKind::Tuple(fields, rest), E::Tup(items)) = (pat.kind, init.kind) else {
            return Ok(false);
        };
        if rest.as_opt_usize().is_some() || self.plain_copy_data(self.check.expr_ty(init)) {
            return Ok(false);
        }
        let mut setup = Vec::new();
        let mut bindings = Vec::new();
        for (field, item) in fields.iter().zip(items) {
            let item_ty = self.check.expr_ty(item);
            let key = match field.kind {
                PatKind::Wild => None,
                PatKind::Binding(hir::BindingMode::NONE, key, _, None)
                    if self.check.instantiate(self.check.node_type(key)) == item_ty =>
                {
                    Some(key)
                }
                _ => return Ok(false),
            };
            if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = item.kind
                && self.builtin_projection(place)
                && self.shared_tuple_element(self.check.expr_ty(place))
                && let Some(access) = self.exclusive_place(place, &mut setup)?
            {
                if let Some(key) = key {
                    bindings.push((key, place, access));
                }
            } else if matches!(item_ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                && self.check.expr_ty_adjusted(item) == item_ty
                && self.builtin_projection(item)
                && !item_ty.has_non_region_param()
                && self.program.types.snapshot_ref(item_ty)
            {
                // Copying an already-shared reference out of a projection does
                // not pin a new place. The referent cannot change while that
                // shared reference is live, so a structural snapshot preserves
                // the same value. Restricting the item to a builtin
                // projection makes its evaluation infallible and free
                // of observable effects, so tuple-order setup is irrelevant.
                let name = match key {
                    Some(key) => self.local_name(key),
                    None => self.unique_local(format!(
                        "baDiscard{}",
                        field.hir_id.local_id.as_u32()
                    )),
                };
                setup.push(format!(
                    "let {name}: {} = ({}).clone()",
                    self.ty(item_ty)?,
                    self.expr(item)?
                ));
            } else if matches!(item.kind, E::Call(..) | E::MethodCall(..))
                && let ty::Ref(_, inner, hir::Mutability::Not) = item_ty.kind()
                && self.check.expr_ty_adjusted(item) == item_ty
                && !inner.is_slice()
                && !inner.is_str()
                && self.shared_tuple_element(*inner)
                && !self.program.types.borrowed(*inner)
            {
                // Accessors may have effects. Materialize their immutable
                // results in tuple order, including discarded elements.
                let name = match key {
                    Some(key) => self.local_name(key),
                    None => {
                        self.unique_local(format!("baDiscard{}", field.hir_id.local_id.as_u32()))
                    }
                };
                setup.push(format!(
                    "let {name}: {} = {}",
                    self.ty(*inner)?,
                    self.value(item)?
                ));
            } else {
                return Ok(false);
            }
        }
        lines.extend(setup);
        for (key, place, access) in bindings {
            self.bindings.insert(key, access);
            if let Some(root) = self.place_root(place) {
                self.aliases.insert(key, root);
            }
        }
        Ok(true)
    }

    // Collect place substitutions for a simultaneous borrow of disjoint
    // tuple fields. The original places are exact: Rust's borrow checker has
    // already ruled out whole-tuple use while those borrows are live.
    fn tuple_reference_binding_map(
        &self,
        pat: &'tcx Pat<'tcx>,
        access: &str,
        tuple_ty: Ty<'tcx>,
    ) -> Option<Vec<(hir::HirId, String)>> {
        match pat.kind {
            PatKind::Wild => Some(Vec::new()),
            // A stored tuple of mutable borrows holds copies, not places.
            _ if tuple_ty.is_ref() => None,
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, None)
                if self.check.pat_binding_modes().get(key) == Some(&hir::BindingMode::REF)
                    && self.shared_tuple_element(tuple_ty) =>
            {
                Some(vec![(key, access.to_owned())])
            }
            PatKind::Binding(mode, key, _, None)
                if matches!(
                    mode,
                    hir::BindingMode::NONE | hir::BindingMode::MUT | hir::BindingMode::REF_MUT
                ) && matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) =>
            {
                Some(vec![(key, access.to_owned())])
            }
            PatKind::Ref(inner, ..) => self.tuple_reference_binding_map(inner, access, tuple_ty),
            PatKind::Tuple(fields, rest)
                if rest.as_opt_usize().is_none()
                    && matches!(tuple_ty.kind(), ty::Tuple(types) if types.len() == fields.len()) =>
            {
                let ty::Tuple(types) = tuple_ty.kind() else {
                    return None;
                };
                let mut out = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    let access = if types.len() == 1 && index == 0 {
                        format!("{access}.field0")
                    } else {
                        format!("{access}.{index}")
                    };
                    out.extend(self.tuple_reference_binding_map(field, &access, types[index])?);
                }
                Some(out)
            }
            _ => None,
        }
    }

    // Read each part of an irrefutable pattern from one evaluated value.
    fn bind_parts(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        base: &str,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let ty = self.check.pat_ty(pat);
        match pat.kind {
            PatKind::Wild => Ok(()),
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None)
                if !self.program.types.borrowed(ty) =>
            {
                let local = self.local_name(key);
                lines.push(format!("let {local}: {} = {base}", self.ty(ty)?));
                self.bindings.insert(key, local);
                Ok(())
            }
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None)
                if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not)) =>
            {
                // Match ergonomics bind fields of a shared place by reference.
                // The referent cannot change while that shared reference is
                // live. The materialized owner is a representation snapshot,
                // so reading or moving one field out of it preserves the same
                // immutable value.
                let ty::Ref(_, _, hir::Mutability::Not) = ty.kind() else {
                    return Err("destructuring binding".into());
                };
                if !self.program.types.snapshot_borrowed_data(ty) {
                    return Err("destructuring binding".into());
                }
                let local = self.local_name(key);
                lines.push(format!("let {local}: {} = {base}", self.ty(ty)?));
                self.bindings.insert(key, local);
                Ok(())
            }
            PatKind::Slice(parts, None, []) if matches!(ty.kind(), ty::Array(..)) => {
                for (index, part) in parts.iter().enumerate() {
                    self.bind_parts(part, &format!("{base}[{index}]"), lines)?;
                }
                Ok(())
            }
            PatKind::Struct(_, fields, _)
                if match ty.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => inner.ty_adt_def(),
                    _ => ty.ty_adt_def(),
                }
                .is_some_and(|d| d.is_struct() && d.did().is_local()) =>
            {
                for field in fields {
                    self.bind_parts(field.pat, &format!("{base}.{}", ident(field.ident)), lines)?;
                }
                Ok(())
            }
            PatKind::Struct(_, fields, _)
                if self.program.types.integer_range(ty) =>
            {
                // A core integer range is represented as a tuple. Copy fields
                // can be read out of that representation exactly; moving a
                // non-Copy field would duplicate ownership in Blood.
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                for field in fields {
                    let field_ty = self.check.pat_ty(field.pat);
                    if !self.tcx.type_is_copy_modulo_regions(env, field_ty) {
                        return Err("destructuring binding".into());
                    }
                    let index = self.check.field_index(field.hir_id).as_usize();
                    self.bind_parts(field.pat, &format!("{base}.{index}"), lines)?;
                }
                Ok(())
            }
            _ => Err("destructuring binding".into()),
        }
    }

    fn has_mutable_pattern_binding(pat: &Pat<'tcx>) -> bool {
        let mut found = false;
        pat.walk(|part| {
            found |= matches!(part.kind, PatKind::Binding(hir::BindingMode::MUT, _, _, _));
            true
        });
        found
    }

    // Rust's `mut` in a by-value pattern only changes the ownership of the
    // bound local. Blood pattern bindings are copies in a plain match, so
    // rebind them before the arm: moving the copy is the same bit-for-bit
    // transfer as Rust's move, while the unmatched scrutinee remains available
    // to other arms. cloneable_data excludes destructors, mutable references
    // and interior mutability, so the inaccessible duplicate cannot be observed.
    // Or-patterns are kept conservative because their structurally distinct
    // bindings may not all be in scope in the generated alternative.
    fn mutable_pattern_rebinds(&self, pat: &'tcx Pat<'tcx>) -> Result<Vec<String>, String> {
        let mut names = Vec::new();
        let mut has_or = false;
        let mut invalid = false;
        pat.walk(|part| {
            has_or |= matches!(part.kind, PatKind::Or(_));
            if matches!(part.kind, PatKind::Binding(hir::BindingMode::MUT, _, _, _)) {
                if let PatKind::Binding(_, key, _, None) = part.kind {
                    let binding_ty = self.check.instantiate(self.check.node_type(key));
                    if !self.program.types.cloneable_data(binding_ty) {
                        invalid = true;
                    }
                    names.push(self.local_name(key));
                }
            }
            true
        });
        if has_or && !names.is_empty() {
            return Err("mutable alternative pattern binding".into());
        }
        if invalid {
            return Err("mutable pattern data".into());
        }
        names.sort();
        names.dedup();
        Ok(names
            .into_iter()
            .map(|name| format!("let {name} = move {name}"))
            .collect())
    }

    fn rebind_mutable_pattern(&self, pat: &'tcx Pat<'tcx>, body: String) -> Result<String, String> {
        let prologue = self.mutable_pattern_rebinds(pat)?;
        Ok(if prologue.is_empty() {
            body
        } else {
            Self::prepend_prologue(prologue, body)
        })
    }

    fn pattern_moves_value(&self, pat: &'tcx Pat<'tcx>) -> bool {
        let ty = self.check.pat_ty(pat);
        match pat.kind {
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, _, _, sub) => {
                (!self.program.types.borrowed(ty) && !self.program.types.is_copy(ty))
                    || sub.is_some_and(|sub| self.pattern_moves_value(sub))
            }
            PatKind::Struct(_, fields, _) => fields
                .iter()
                .any(|field| self.pattern_moves_value(field.pat)),
            PatKind::TupleStruct(_, parts, _)
            | PatKind::Tuple(parts, _)
            | PatKind::Or(parts)
            | PatKind::Slice(parts, _, _) => {
                parts.iter().any(|part| self.pattern_moves_value(part))
            }
            PatKind::Ref(inner, _, _) | PatKind::Deref(inner) => self.pattern_moves_value(inner),
            _ => false,
        }
    }

    // A tail match may extract the owned I/O payload or forward the
    // original error. Bind the catch-all explicitly when Rust uses `_`.
    fn owned_error_match(
        &self,
        expr: &'tcx Expr<'tcx>,
        head: &'tcx Expr<'tcx>,
        arms: &[hir::Arm<'tcx>],
    ) -> Option<hir::HirId> {
        let binding = self.expr_local(head)?;
        let (last, variants) = arms.split_last()?;
        if !self.is_body_tail(expr)
            || !self.program.types.io_error_enum(self.check.expr_ty(head))
            || !self.check.expr_adjustments(head).is_empty()
            || !matches!(
                last.pat.kind,
                PatKind::Wild | PatKind::Binding(hir::BindingMode::NONE, _, _, None)
            )
            || arms.iter().any(|arm| arm.guard.is_some())
            || !variants.iter().all(|arm| match arm.pat.kind {
                PatKind::Expr(_) => true,
                PatKind::TupleStruct(_, [inner], _) => {
                    matches!(
                        inner.kind,
                        PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                    ) && self
                        .check
                        .pat_ty(inner)
                        .ty_adt_def()
                        .is_some_and(|def| crate::types::is_io_error(self.tcx, def.did()))
                }
                _ => false,
            })
            || !variants
                .iter()
                .any(|arm| matches!(arm.pat.kind, PatKind::TupleStruct(..)))
        {
            return None;
        }
        let body = self.tcx.hir_body_owned_by(self.id.as_local()?);
        let param = body.params.iter().position(|p| p.pat.hir_id == binding)?;
        self.program.functions[&self.key]
            .owned
            .contains(&param)
            .then_some(binding)
    }

    // An owned error whose arms either move the I/O payload out or keep the
    // whole value through `name @ Variant(_)`. The two groups cannot share one
    // borrowed subject, so the caller moves the whole-value arms inward.
    fn owned_error_at_match(
        &self,
        expr: &'tcx Expr<'tcx>,
        head: &'tcx Expr<'tcx>,
        arms: &[hir::Arm<'tcx>],
    ) -> bool {
        let Some(binding) = self.expr_local(head) else { return false };
        let ty = self.check.expr_ty(head);
        let Some(def) = ty.ty_adt_def() else { return false };
        if !self.is_body_tail(expr)
            || !self.program.types.io_error_enum(ty)
            || !self.check.expr_adjustments(head).is_empty()
        {
            return false;
        }
        let mut whole = false;
        let supported = arms.iter().all(|arm| {
            arm.guard.is_none() && match arm.pat.kind {
                PatKind::Expr(_) => true,
                PatKind::TupleStruct(_, [inner], _) => matches!(
                    inner.kind,
                    PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                ),
                PatKind::Binding(hir::BindingMode::NONE, _, _, Some(inner)) => {
                    whole = true;
                    let parts = match inner.kind {
                        PatKind::Or(parts) => parts,
                        _ => std::slice::from_ref(inner),
                    };
                    parts.iter().all(|part| {
                        let empty = match part.kind {
                            PatKind::Expr(_) => true,
                            PatKind::TupleStruct(_, fields, _) =>
                                fields.iter().all(|field| matches!(field.kind, PatKind::Wild)),
                            _ => false,
                        };
                        empty && self.enum_pattern_variant(part, def).is_some_and(|(_, covered)| covered)
                    })
                }
                _ => false,
            }
        });
        let Some(owner) = self.id.as_local() else { return false };
        whole && supported
            && self.tcx.hir_body_owned_by(owner).params.iter()
                .position(|param| param.pat.hir_id == binding)
                .is_some_and(|param| self.program.functions[&self.key].owned.contains(&param))
    }

    fn temporary_match_subject(&self, mut head: &'tcx Expr<'tcx>) -> bool {
        while let E::DropTemps(inner) | E::Use(inner, _) = head.kind {
            head = inner;
        }
        !matches!(
            head.kind,
            E::Path(_) | E::Field(..) | E::Index(..) | E::Unary(UnOp::Deref, _) | E::AddrOf(..)
        )
    }

    fn float_literal(&self, pat: &Pat<'_>) -> bool {
        matches!(pat.kind, PatKind::Expr(_)) && self.check.pat_ty(pat).is_floating_point()
    }

    fn slice_pattern_inner<'p>(&self, mut pat: &'p Pat<'tcx>) -> &'p Pat<'tcx> {
        while let PatKind::Ref(inner, ..) = pat.kind {
            pat = inner;
        }
        pat
    }

    fn is_slice_pattern(&self, pat: &'tcx Pat<'tcx>) -> bool {
        let inner = self.slice_pattern_inner(pat);
        matches!(inner.kind, PatKind::Slice(..))
            && matches!(self.check.pat_ty(inner).peel_refs().kind(), ty::Slice(_))
    }

    // Blood deliberately has no slice patterns. Compile supported patterns
    // to a whole-value binding, a length/index guard, and arm-local
    // bindings. This preserves Rust's single scrutinee evaluation and the
    // fall-through behavior of a failed match.
    fn slice_pattern_plan(
        &mut self,
        pat: &'tcx Pat<'tcx>,
    ) -> Result<Option<(String, Vec<String>)>, String> {
        let inner = self.slice_pattern_inner(pat);
        let PatKind::Slice(parts, rest, suffix) = inner.kind else {
            return Ok(None);
        };
        if !suffix.is_empty() {
            return Err("slice suffix pattern".into());
        }
        let ty::Slice(element) = self.check.pat_ty(inner).peel_refs().kind() else {
            return Ok(None);
        };
        let scalar = !wide_int(*element)
            && (element.is_numeric() || element.is_bool() || element.is_char());
        let binder = self.unique_local(format!("baSlice{}", pat.hir_id.local_id.as_u32()));
        let fixed = parts.len();
        let mut tests = Vec::new();
        if rest.is_some() {
            tests.push(format!("{binder}.len() >= {fixed}"));
        } else {
            tests.push(format!("{binder}.len() == {fixed}"));
        }
        let mut prologue = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let access = format!("{binder}[{index}]");
            if matches!(part.kind, PatKind::Binding(..))
                && self.check.pat_ty(part).ref_mutability() == Some(hir::Mutability::Mut)
            {
                return Err("mutable slice pattern".into());
            }
            match part.kind {
                PatKind::Wild => (),
                PatKind::Binding(_, key, _, None)
                    if !scalar && self.check.pat_binding_modes().get(key) == Some(&hir::BindingMode::REF) =>
                {
                    // A shared binding names the element in the matched view.
                    // Reading it into an owned local would move or clone it.
                    self.bindings.insert(key, access);
                }
                _ if !scalar => return Err("non-scalar slice pattern".into()),
                PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None) => {
                    let local = self.local_name(key);
                    prologue.push(format!("let {local}: {} = {access}", self.ty(*element)?));
                    self.bindings.insert(key, local);
                }
                PatKind::Expr(value) => {
                    let PatExprKind::Lit { ref lit, negated } = value.kind else {
                        return Err("slice pattern element".into());
                    };
                    let sign = if negated { "-" } else { "" };
                    tests.push(format!("{access} == {sign}{}", literal(lit)?));
                }
                PatKind::Or(alternatives) => {
                    let mut choices = Vec::new();
                    for choice in alternatives {
                        let PatKind::Expr(value) = choice.kind else {
                            return Err("slice pattern alternative".into());
                        };
                        let PatExprKind::Lit { ref lit, negated } = value.kind else {
                            return Err("slice pattern alternative".into());
                        };
                        let sign = if negated { "-" } else { "" };
                        choices.push(format!("{access} == {sign}{}", literal(lit)?));
                    }
                    tests.push(format!("({})", choices.join(" || ")));
                }
                _ => return Err("slice pattern element".into()),
            }
        }
        if let Some(rest) = rest {
            if matches!(rest.kind, PatKind::Binding(..))
                && self.check.pat_ty(rest).ref_mutability() != Some(hir::Mutability::Not)
            {
                return Err("mutable slice pattern".into());
            }
            match rest.kind {
                PatKind::Wild => (),
                PatKind::Binding(_, key, _, sub)
                    if sub.is_none_or(|sub| matches!(sub.kind, PatKind::Wild)) =>
                {
                    let local = self.local_name(key);
                    let mapped = self.program.types.signature_type(self.check.pat_ty(rest))?;
                    prologue.push(format!("let {local}: {mapped} = {binder}[{fixed}..]"));
                    self.bindings.insert(key, local);
                }
                _ => return Err("slice rest pattern".into()),
            }
        }
        let pattern = format!("{binder} if {}", tests.join(" && "));
        Ok(Some((pattern, prologue)))
    }

    fn prepend_prologue(prologue: Vec<String>, code: String) -> String {
        let mut lines = prologue;
        lines.push(code);
        block(&lines)
    }

    fn direct_with_prologue(&mut self, prologue: Vec<String>, body: &'tcx Expr<'tcx>) -> Code {
        let value = self.direct_value(body)?;
        Ok(Self::prepend_prologue(prologue, value))
    }

    // The standard deque accessors have the same snapshot boundary as
    // a checked local accessor. Only expose it to an immediate Some binding.
    fn copied_item_option(&mut self, init: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, base, [], _) = init.kind else { return None };
        let method = self.check.type_dependent_def_id(init.hir_id)?;
        let ty::Ref(_, item, hir::Mutability::Not) =
            *self.program.types.option_payload(self.check.expr_ty(init))?.kind() else { return None };
        let ty::Alias(_, alias) = item.kind() else { return None };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else { return None };
        if !self.tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id) {
            return None;
        }
        if method.is_local()
            && self.program.functions.get(&Key::original(method))?.snapshot_borrows
        {
            return Some(self.value(init));
        }
        if self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.crate_name(method.krate).as_str() == "alloc"
            && matches!(self.tcx.item_name(method).as_str(), "front" | "back")
            && let ty::Adt(def, args) = self.check.expr_ty(base).kind()
            && self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
            && self.program.types.global_allocator(args)
            && args.type_at(0) == item
            && self.local_field_place(base)
        {
            self.method_witnesses.push((
                rustc_span::Symbol::intern("Copy"), self.tcx.mk_args(&[item.into()]),
            ));
            let recv = self.direct_value(base).ok()?;
            let index = if self.tcx.item_name(method).as_str() == "front" {
                "0u64".to_string()
            } else {
                format!("{recv}.len() - 1u64")
            };
            let item = self.ty(item).ok()?;
            return Some(Ok(format!(
                "(if {recv}.len() == 0 {{ Option<{item}>.None }} else {{ Option<{item}>.Some({recv}[{index}]) }})"
            )));
        }
        None
    }

    // A by-value whole @ Some(_) tests only the discriminant. Bind the
    // option itself so the arm can consume it without a second move.
    fn owned_some_binding(&self, pat: &Pat<'tcx>, head: &Expr<'tcx>) -> Option<hir::HirId> {
        let PatKind::Binding(hir::BindingMode::NONE, key, _, Some(sub)) = pat.kind else {
            return None;
        };
        let PatKind::TupleStruct(ref path, fields, dots) = sub.kind else {
            return None;
        };
        let ctor = self.check.qpath_res(path, sub.hir_id).opt_def_id()?;
        ((fields.is_empty() && dots.as_opt_usize() == Some(0)
            || matches!(fields, [field] if matches!(field.kind, PatKind::Wild)))
            && self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
            && matches!(head.kind, E::Call(..) | E::MethodCall(..))
            && matches!(self.check.expr_ty(head).kind(), ty::Adt(def, _)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)))
            .then_some(key)
    }

    // Only a whole-arm binding names the hoisted subject; nested ones name a part.
    fn has_structural_at(pat: &hir::Pat<'_>) -> bool {
        let structural = |part: &hir::Pat<'_>| {
            matches!(
                part.kind,
                PatKind::Struct(..) | PatKind::TupleStruct(..) | PatKind::Tuple(..)
            )
        };
        matches!(pat.kind, PatKind::Binding(_, _, _, Some(sub))
            if structural(sub)
                || matches!(sub.kind, PatKind::Or(parts) if parts.iter().any(structural)))
    }

    fn range_pattern_bound(&self, bound: &hir::PatExpr<'_>) -> Result<String, String> {
        match bound.kind {
            PatExprKind::Lit { ref lit, negated } => Ok(format!(
                "{}{}",
                if negated { "-" } else { "" },
                literal(lit)?
            )),
            PatExprKind::Path(ref path) => {
                let Res::Def(DefKind::Const | DefKind::AssocConst, id) =
                    self.check.qpath_res(path, bound.hir_id)
                else {
                    return Err("non-constant range pattern".into());
                };
                let args = self.check.node_args(bound.hir_id);
                if args.len() != self.tcx.generics_of(id).count()
                    || args.has_non_region_param()
                    || args.has_escaping_bound_vars()
                {
                    return Err("generic range constant".into());
                }
                let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
                let value = self
                    .tcx
                    .const_eval_resolve(
                        ty::TypingEnv::fully_monomorphized(),
                        constant,
                        bound.span,
                    )
                    .map_err(|_| "unevaluated range constant".to_string())?;
                let ty = self.check.instantiate(self.check.node_type(bound.hir_id));
                if !ty.is_integral() && !ty.is_char() {
                    return Err("non-integral range constant".into());
                }
                self.render_constant(ty, value)
            }
        }
    }

    // Guard test for a name bound against literal or inclusive/exclusive
    // range alternatives. Exactness matches the arm-level range lowering:
    // comparisons on the already evaluated subject, unsigned or signed as
    // the pattern type dictates, inclusive upper bound never incremented.
    fn range_alternative_tests(&self, name: &str, parts: &[hir::Pat<'tcx>]) -> Result<String, String> {
        let bound = |bound: &hir::PatExpr<'_>| self.range_pattern_bound(bound);
        let mut choices = Vec::new();
        for part in parts {
            choices.push(match part.kind {
                PatKind::Expr(value) => format!("{name} == {}", bound(value)?),
                PatKind::Range(lo, hi, end) => {
                    let upper = match end {
                        hir::RangeEnd::Included => "<=",
                        hir::RangeEnd::Excluded => "<",
                    };
                    let mut tests = Vec::new();
                    for (limit, op) in [(lo, ">="), (hi, upper)] {
                        if let Some(limit) = limit {
                            tests.push(format!("{name} {op} {}", bound(limit)?));
                        }
                    }
                    tests.join(" && ")
                }
                _ => return Err("range alternative".into()),
            });
        }
        Ok(if let [only] = &choices[..] {
            only.clone()
        } else {
            format!("(({}))", choices.join(") || ("))
        })
    }

    fn alternative_patterns(
        &mut self,
        alternatives: &'tcx [Pat<'tcx>],
    ) -> Result<Vec<String>, String> {
        for alternative in alternatives {
            let mut arrays = false;
            alternative.walk(|part| {
                arrays |= matches!(part.kind, PatKind::Slice(..));
                true
            });
            if arrays {
                return Err("pattern".into());
            }
        }
        let guards = self.pattern_guards.borrow().len();
        self.or_pattern_depth.set(self.or_pattern_depth.get() + 1);
        let patterns = alternatives
            .iter()
            .map(|part| self.pattern(part))
            .collect::<Result<Vec<_>, _>>();
        self.or_pattern_depth.set(self.or_pattern_depth.get() - 1);
        if self.pattern_guards.borrow().len() != guards {
            return Err("constant alternative pattern".into());
        }
        patterns
    }

    fn arm_pattern(&mut self, pat: &'tcx Pat<'tcx>) -> Code {
        // `binding @ range-or-literal` — Blood guards bind the subject, so the
        // user binding itself can carry the guard: exactness is unchanged
        // because the subject is evaluated before matching either way.
        if let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, Some(sub)) =
            pat.kind
        {
            let literal_or_range = |part: &hir::Pat<'_>| {
                matches!(part.kind, PatKind::Range(..))
                    || matches!(part.kind, PatKind::Expr(p) if matches!(p.kind, PatExprKind::Lit { .. }))
            };
            let rangeish = literal_or_range(sub)
                || matches!(sub.kind, PatKind::Or(parts) if !parts.is_empty() && parts.iter().all(|part| literal_or_range(part)));
            let ty = self.check.pat_ty(pat);
            if rangeish && (ty.is_integral() || ty.is_char()) {
                let name = self.local_name(key);
                let alternatives = match sub.kind {
                    PatKind::Or(parts) => parts,
                    _ => std::slice::from_ref(sub),
                };
                // Route the test through the implicit-guard channel so the
                // arm joins it correctly with user guards and other implicit
                // ones: the binding itself is the user name, not ba-prefixed,
                // and guard detection keys on generated names.
                let test = self.range_alternative_tests(&name, alternatives)?;
                self.pattern_guards.borrow_mut().push(test);
                return Ok(name);
            }
        }
        // `binding @ struct-or-variant` — the arm destructures the subpattern
        // and the binding is the whole subject again. The match hoists its
        // subject into a local; the arm body then re-binds it by copy, which
        // is transparent for Blood value semantics. Mutable reborrow bindings
        // stay unsupported: copying them would split the mutation.
        if let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, Some(sub)) =
            pat.kind
        {
            let structural = |part: &hir::Pat<'_>| {
                matches!(
                    part.kind,
                    PatKind::Struct(..) | PatKind::TupleStruct(..) | PatKind::Tuple(..)
                )
            };
            let structural = structural(sub)
                || matches!(sub.kind, PatKind::Or(parts) if !parts.is_empty() && parts.iter().any(|part| structural(part)));
            let mode = match pat.kind {
                PatKind::Binding(mode, _, _, _) => mode,
                _ => hir::BindingMode::NONE,
            };
            let at = self.at_subject.take();
            if structural
                && let Some((subject, subject_is_ref)) = at
                && (mode == hir::BindingMode::NONE || subject_is_ref)
            {
                let name = self.local_name(key);
                self.at_prologues
                    .borrow_mut()
                    .push(format!("let {name} = {subject}"));
                return self.arm_pattern(sub);
            }
        }
        if self.float_literal(pat)
            && let PatKind::Expr(value) = pat.kind
            && let PatExprKind::Lit { ref lit, negated } = value.kind
        {
            // Blood has no float literal patterns. Rust compares them with ==.
            let name = self.unique_local(format!("baFloat{}", pat.hir_id.local_id.as_u32()));
            let sign = if negated { "-" } else { "" };
            return Ok(format!("{name} if {name} == {sign}{}", literal(lit)?));
        }
        if let PatKind::Slice(parts, None, []) = pat.kind
            && matches!(self.check.pat_ty(pat).kind(), ty::Array(..))
            && parts.iter().all(|part| {
                matches!(
                    part.kind,
                    PatKind::Expr(p) if matches!(p.kind, PatExprKind::Lit { .. })
                )
            })
            && !parts.is_empty()
        {
            // Blood has no array literal patterns. A guard comparing each
            // element in order is exact: match arms fall through when the
            // guard is false, and literal equality needs no binding.
            let name = self.unique_local(format!("baArray{}", pat.hir_id.local_id.as_u32()));
            let mut tests = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let PatKind::Expr(p) = part.kind else {
                    unreachable!()
                };
                let PatExprKind::Lit { ref lit, negated } = p.kind else {
                    unreachable!()
                };
                tests.push(format!(
                    "{name}[{index}] == {}{}",
                    if negated { "-" } else { "" },
                    literal(lit)?
                ));
            }
            return Ok(format!("{name} if {}", tests.join(" && ")));
        }
        let ranges = match pat.kind {
            PatKind::Range(..) => std::slice::from_ref(pat),
            PatKind::Or(parts) if parts.iter().any(|p| matches!(p.kind, PatKind::Range(..))) => {
                parts
            }
            _ => return self.pattern(pat),
        };
        let ty = self.check.pat_ty(pat);
        if !ty.is_integral() && !ty.is_char() {
            return Err("non-integral range pattern".into());
        }
        // Blood guards bind the already evaluated subject. Keep the original
        // bound so an inclusive maximum never requires adding one.
        let name = self.unique_local(format!("baRange{}", pat.hir_id.local_id.as_u32()));
        let test = self.range_alternative_tests(&name, ranges)?;
        Ok(format!("{name} if {test}"))
    }

    // A shared field can feed a single Clone witness in a constructor.
    // Keep the arm binding itself as the receiver. Projecting the payload
    // again would evaluate the match subject twice, and a snapshot could
    // hide mutations through the reference.
    fn immediate_field_clone(&self, key: hir::HirId) -> bool {
        let mut parents = self.tcx.hir_parent_iter(key);
        let Some((_, hir::Node::Pat(pattern))) = parents.next() else {
            return false;
        };
        let PatKind::TupleStruct(_, fields, _) = pattern.kind else {
            return false;
        };
        let Some((_, hir::Node::Arm(arm))) = parents.next() else {
            return false;
        };
        let Some((_, hir::Node::Expr(owner))) = parents.next() else {
            return false;
        };
        let E::Match(head, _, hir::MatchSource::Normal) = owner.kind else {
            return false;
        };
        if arm.guard.is_some()
            || !self.fixed_local(head)
            || !matches!(self.check.expr_ty(head).kind(), ty::Ref(_, _, hir::Mutability::Not))
        {
            return false;
        }
        let E::Call(callee, args) = arm.body.kind else {
            return false;
        };
        if !matches!(callee.kind, E::Path(ref path)
            if matches!(self.check.qpath_res(path, callee.hir_id), Res::Def(DefKind::Ctor(..), _)))
        {
            return false;
        }
        let mut bindings = HashSet::new();
        for field in fields {
            match field.kind {
                PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, id, _, None) => {
                    bindings.insert(id);
                }
                PatKind::Wild => {}
                _ => return false,
            }
        }
        // Accept only disjoint fields, each used once. In particular an
        // earlier constructor argument cannot mutate a later receiver.
        for arg in args {
            let source = match arg.kind {
                E::Lit(_) => continue,
                E::Unary(UnOp::Deref, value)
                    if self.check.expr_ty(arg).is_primitive()
                        && self.check.type_dependent_def_id(arg.hir_id).is_none()
                        && self.expr_local(value) != Some(key) => value,
                E::MethodCall(_, receiver, [], _)
                    if Self::builtin_read(&self.check, receiver)
                        && self.check.type_dependent_def_id(arg.hir_id) == self.tcx.lang_items().clone_fn()
                        && matches!(self.check.expr_ty(receiver).kind(),
                            ty::Ref(_, inner, hir::Mutability::Not) if *inner == self.check.expr_ty(arg))
                        && self.structural_clone_struct(self.check.expr_ty(arg)) =>
                {
                    receiver
                }
                _ => return false,
            };
            if !self.expr_local(source).is_some_and(|id| bindings.remove(&id)) {
                return false;
            }
        }
        !bindings.contains(&key)
    }

    // Each field is read directly from the arm. Reject any other use,
    // including guards or expressions that could retain a reference.
    fn debug_tuple_binding(&self, key: hir::HirId) -> bool {
        if self.fmt_target.is_none() {
            return false;
        }
        let mut parents = self.tcx.hir_parent_iter(key);
        let Some((_, hir::Node::Pat(pattern))) = parents.next() else { return false };
        let PatKind::TupleStruct(_, fields, _) = pattern.kind else { return false };
        let Some((_, hir::Node::Arm(arm))) = parents.next() else { return false };
        let Some((_, hir::Node::Expr(owner))) = parents.next() else { return false };
        let E::Match(head, _, hir::MatchSource::Normal) = owner.kind else { return false };
        if arm.guard.is_some() || !self.fixed_local(head)
            || !matches!(self.check.expr_ty(head).kind(), ty::Ref(_, _, hir::Mutability::Not))
        {
            return false;
        }
        let mut bindings = HashSet::new();
        for field in fields {
            let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, id, _, None) = field.kind
                else { return false };
            bindings.insert(id);
        }
        let E::MethodCall(_, receiver, [], _) = arm.body.kind else { return false };
        let Some(id) = self.check.type_dependent_def_id(arm.body.hir_id) else { return false };
        if !self.standard_debug_method(id) || self.tcx.item_name(id).as_str() != "finish" {
            return false;
        }
        let Ok((_, true, values)) = self.fmt_debug_chain(receiver) else { return false };
        values.iter().all(|(label, value)| {
            label.is_none() && self.expr_local(value).is_some_and(|id| bindings.remove(&id))
        }) && bindings.is_empty()
    }

    // A borrowed payload used only as the value of a DebugStruct::field
    // call can be read directly from the match arm. A generic snapshot
    // still needs the same Copy and Freeze witnesses as indexed reads.
    fn debug_field_binding(&self, key: hir::HirId, inner: Ty<'tcx>) -> bool {
        if self.fmt_debug_builders.is_empty()
            || !matches!(inner.kind(), ty::Alias(..) | ty::Param(_))
        {
            return false;
        }
        let Some(arm) = self.tcx.hir_parent_iter(key).find_map(|(_, node)| match node {
            hir::Node::Arm(arm) => Some(arm),
            _ => None,
        }) else { return false };
        let E::Block(body, None) = arm.body.kind else { return false };
        let [statement] = body.stmts else { return false };
        let StmtKind::Semi(call) = statement.kind else { return false };
        if arm.guard.is_some() || body.expr.is_some() {
            return false;
        }
        let E::MethodCall(_, builder, [label, value], _) = call.kind else { return false };
        if !matches!(self.fmt_debug_builder(builder), Some(DebugBuilder::Struct(_)))
            || !matches!(label.kind, E::Lit(_))
            || self.expr_local(value) != Some(key)
            || !self.check.type_dependent_def_id(call.hir_id).is_some_and(|id|
                !id.is_local() && self.tcx.trait_of_assoc(id).is_none()
                    && self.tcx.item_name(id).as_str() == "field")
        {
            return false;
        }
        let Some(freeze) = self.tcx.lang_items().freeze_trait() else { return false };
        self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, freeze, [inner]));
        self.copy_witness(inner).is_ok()
    }

    fn scalar_test_pattern(&self, pat: &Pat<'tcx>) -> bool {
        let ty = self.check.pat_ty(pat);
        (ty.is_char() || (ty.is_integral() && !crate::types::wide_int(ty)))
            && (matches!(pat.kind, PatKind::Range(..))
                || matches!(pat.kind, PatKind::Expr(p) if matches!(p.kind, PatExprKind::Lit { .. })))
    }

    // C(x @ a) | C(x @ b): one constructor and one binding, so the arm is
    // C(x) guarded by the disjunction of the tests.
    fn shared_binding_tests(
        &self,
        alternatives: &'tcx [Pat<'tcx>],
    ) -> Option<(hir::HirId, Vec<&'tcx Pat<'tcx>>)> {
        let mut shared = None;
        let mut tests = Vec::new();
        for part in alternatives {
            let PatKind::TupleStruct(ref path, [field], dots) = part.kind else { return None };
            let PatKind::Binding(hir::BindingMode::NONE, key, _, Some(test)) = field.kind else {
                return None;
            };
            let found = (self.check.qpath_res(path, part.hir_id), key);
            if dots.as_opt_usize().is_some()
                || !self.scalar_test_pattern(test)
                || *shared.get_or_insert(found) != found
            {
                return None;
            }
            tests.push(test);
        }
        Some((shared?.1, tests))
    }

    fn pattern(&mut self, pat: &'tcx Pat<'tcx>) -> Code {
        match pat.kind {
            // In a nested "payload @ Variant(_)" the outer match subject
            // is not the binding. Keep the complete payload in the pattern
            // and test its discriminant before the explicit guard.
            PatKind::Binding(
                hir::BindingMode::NONE | hir::BindingMode::REF, key, _, Some(sub),
            ) if self.or_pattern_depth.get() == 0
                && let PatKind::TupleStruct(_, parts, _) = sub.kind
                && parts.iter().all(|p| matches!(p.kind, PatKind::Wild))
                && let ty::Ref(_, inner, hir::Mutability::Not) =
                    *self.check.instantiate(self.check.node_type(key)).kind()
                && let ty::Adt(def, _) = *inner.kind()
                && def.is_enum()
                && def.did().is_local()
                && !self.program.types.is_partial_view(inner)
                && let Some((index, true)) = self.enum_pattern_variant(sub, def)
                && let hir::Node::Pat(parent) = self.tcx.parent_hir_node(pat.hir_id)
                && matches!(parent.kind, PatKind::TupleStruct(..) | PatKind::Tuple(..))
                && matches!(self.tcx.parent_hir_node(parent.hir_id), hir::Node::Arm(_)) =>
            {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if !inner.is_freeze(self.tcx, env) || self.program.types.has_observable_drop(inner, env) {
                    return Err("observable nested pattern binding".into());
                }
                let binding = self.local_name(key);
                let variant = ident(def.variant(index).name);
                self.pattern_guards.borrow_mut().push(format!("{binding} is .{variant}"));
                Ok(binding)
            }
            PatKind::Binding(
                hir::BindingMode::NONE | hir::BindingMode::MUT | hir::BindingMode::REF,
                key,
                _,
                None,
            ) => {
                // Match ergonomics can bind a reference even without an
                // explicit ref modifier. Blood captures a separate value.
                let binding_ty = self.check.instantiate(self.check.node_type(key));
                let by_value_mutable = matches!(pat.kind, PatKind::Binding(hir::BindingMode::MUT, _, _, _));
                if by_value_mutable
                    && matches!(binding_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                {
                    return Err("mutable reference pattern".into());
                }
                if let ty::Ref(_, inner, mutability) = binding_ty.kind()
                    && !crate::types::mutable_view(self.tcx, binding_ty)
                    && !self.unit_view_locals.contains(&key)
                    && (*mutability == hir::Mutability::Mut
                        || (!inner
                            .is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
                            && !self.program.types.cloneable_data(*inner)
                            && !self.immediate_field_clone(key)
                            && !(self.debug_tuple_binding(key) && self.local_derived_debug(*inner).is_some())
                            && !self.debug_field_binding(key, *inner)))
                {
                    return Err("mutable pattern alias".into());
                }
                Ok(self.local_name(key))
            }
            // name @ literal inside a constructor: bind the scalar and test it
            // in the arm guard.
            PatKind::Binding(hir::BindingMode::NONE, key, _, Some(sub))
                if self.or_pattern_depth.get() == 0 && self.scalar_test_pattern(sub) =>
            {
                let name = self.local_name(key);
                let test = self.range_alternative_tests(&name, std::slice::from_ref(sub))?;
                self.pattern_guards.borrow_mut().push(test);
                Ok(name)
            }
            PatKind::Or(alternatives)
                if self.or_pattern_depth.get() == 0
                    && let Some((key, tests)) = self.shared_binding_tests(alternatives) =>
            {
                let name = self.local_name(key);
                let tests = tests
                    .into_iter()
                    .map(|test| self.range_alternative_tests(&name, std::slice::from_ref(test)))
                    .collect::<Result<Vec<_>, _>>()?;
                let code = self.pattern(&alternatives[0])?;
                let mut guards = self.pattern_guards.borrow_mut();
                guards.pop();
                guards.push(format!("({})", tests.join(" || ")));
                Ok(code)
            }
            PatKind::Wild => Ok("_".into()),
            PatKind::Ref(p, ..) => self.pattern(p),
            // A fixed-length array type already determines the length, so a
            // pattern of only wildcards carries no test or binding at all.
            PatKind::Slice(parts, None, [])
                if matches!(self.check.pat_ty(pat).kind(), ty::Array(..))
                    && parts.iter().all(|part| matches!(part.kind, PatKind::Wild)) =>
            {
                Ok("_".into())
            }
            // A successful get with constant bounds fixes the length too.
            PatKind::Slice(parts, None, [])
                if self.constant_get_len(pat) == Some(parts.len() as u128)
                    && let ty::Slice(element) = self.check.pat_ty(pat).peel_refs().kind()
                    && (crate::types::shared_str(*element) || scalar_default(*element).is_some()) =>
            {
                let name = self.unique_local(format!("baParts{}", pat.hir_id.local_id.as_u32()));
                for (index, part) in parts.iter().enumerate() {
                    match part.kind {
                        PatKind::Wild => (),
                        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => {
                            self.bindings.insert(key, format!("{name}[{index}]"));
                        }
                        _ => return Err("pattern".into()),
                    }
                }
                Ok(name)
            }
            // An array of plain bindings always matches. Bind it whole and
            // read the elements from that copy. Generic elements are copied
            // bitwise through the Copy witness: destructuring a Copy array is
            // a move in Rust, never a user-defined Clone dispatch.
            PatKind::Slice(parts, None, [])
                if let ty::Array(element, _) = self.check.pat_ty(pat).kind() =>
            {
                let name = self.unique_local(format!("baParts{}", pat.hir_id.local_id.as_u32()));
                if parts.is_empty() {
                    return Ok(name);
                }
                let generic_copy = matches!(element.kind(), ty::Param(_) | ty::Alias(..));
                let concrete_copy = scalar_default(*element).is_some()
                    || (self.program.types.is_copy(*element) && self.plain_copy_data(*element));
                if !generic_copy && (!concrete_copy || wide_int(*element)) {
                    return Err("pattern".into());
                }
                let copy_witness = if generic_copy {
                    Some(self.copy_witness(*element)?)
                } else {
                    None
                };
                for (index, part) in parts.iter().enumerate() {
                    match part.kind {
                        PatKind::Wild => (),
                        PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::REF,
                            key,
                            _,
                            None,
                        ) if !matches!(
                            self.check.instantiate(self.check.node_type(key)).kind(),
                            ty::Ref(_, _, hir::Mutability::Mut)
                        ) =>
                        {
                            let access = format!("{name}[{index}]");
                            let value = if let Some(witness) = &copy_witness {
                                format!("{witness}.copy_value({access})")
                            } else {
                                access
                            };
                            self.bindings.insert(key, value);
                        }
                        _ => return Err("pattern".into()),
                    }
                }
                Ok(name)
            }
            PatKind::Tuple([], rest) if rest.as_opt_usize().is_none() => Ok("()".into()),
            PatKind::Tuple([field], rest) if rest.as_opt_usize().is_none() => {
                Ok(format!("BaTuple1 {{ field0: {} }}", self.pattern(field)?))
            }
            PatKind::Tuple(fields, rest) if fields.len() >= 2 && rest.as_opt_usize().is_none() => {
                let fields = fields
                    .iter()
                    .map(|field| self.pattern(field))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            PatKind::Range(..) if self.or_pattern_depth.get() == 0 => {
                // Nested positions (inside constructors, tuples, structs)
                // cannot carry Blood pattern ranges either, but a binding in
                // the pattern is visible to the arm guard: bind fresh and
                // push the range test through the implicit-guard channel.
                // Inside an or-pattern alternative this is unsound: sibling
                // alternatives would not bind the fresh name, and Blood
                // rejects the mismatch — so the whole pattern stays a todo.
                let ty = self.check.pat_ty(pat);
                if !ty.is_integral() && !ty.is_char() {
                    return Err("non-integral range pattern".into());
                }
                let name = self.unique_local(format!("baRange{}", pat.hir_id.local_id.as_u32()));
                let test = self.range_alternative_tests(&name, std::slice::from_ref(pat))?;
                self.pattern_guards.borrow_mut().push(test);
                Ok(name)
            }
            PatKind::Or(alternatives)
                if self.or_pattern_depth.get() == 0
                    && alternatives.iter().any(|part| matches!(part.kind, PatKind::Range(..)))
                    && alternatives.iter().all(|part| {
                        matches!(part.kind, PatKind::Range(..))
                            || matches!(part.kind, PatKind::Expr(p) if matches!(p.kind, PatExprKind::Lit { .. }))
                    }) =>
            {
                // Every alternative tests the same nested value, so a single
                // fresh binding plus one disjunctive guard is exact.
                let ty = self.check.pat_ty(pat);
                if !ty.is_integral() && !ty.is_char() {
                    return Err("non-integral range pattern".into());
                }
                let name = self.unique_local(format!("baRange{}", pat.hir_id.local_id.as_u32()));
                let test = self.range_alternative_tests(&name, alternatives)?;
                self.pattern_guards.borrow_mut().push(test);
                Ok(name)
            }
            PatKind::Or(alternatives) => {
                // Blood's moved alternatives have Rust's single-move and
                // guard-backtracking ownership discipline, so non-Copy data
                // uses the same pattern without an extra copy.
                let patterns = self.alternative_patterns(alternatives)?;
                Ok(patterns.join(" | "))
            }
            PatKind::TupleStruct(ref path, parts, dots) => {
                if crate::types::cow_str(self.tcx, self.check.pat_ty(pat))
                    || crate::types::cow_byte_slice(self.tcx, self.check.pat_ty(pat))
                {
                    self.program.functions[&self.key].cow_observed.set(true);
                    let ctor = self
                        .check
                        .qpath_res(path, pat.hir_id)
                        .opt_def_id()
                        .ok_or("pattern constructor")?;
                    let cow_variant = self.tcx.item_name(self.tcx.parent(ctor));
                    if dots.as_opt_usize().is_some() || parts.len() != 1 {
                        return Err("cow pattern arity".into());
                    }
                    return Ok(format!(
                        ".{} {{ field0: {} }}",
                        ident(cow_variant),
                        self.pattern(&parts[0])?
                    ));
                }
                let id = self
                    .check
                    .qpath_res(path, pat.hir_id)
                    .opt_def_id()
                    .ok_or("pattern constructor")?;
                let parent = self.tcx.parent(id);
                let variant = self.tcx.item_name(parent);
                if !parent.is_local() && self.tcx.def_kind(parent) != hir::def::DefKind::Variant {
                    let fields_len = self.tcx.adt_def(parent).non_enum_variant().fields.len();
                    if dots.as_opt_usize().is_some() || parts.len() != fields_len {
                        return Err("tuple struct pattern arity".into());
                    }
                    let mut fields = Vec::new();
                    for (index, part) in parts.iter().enumerate() {
                        fields.push(format!("field{index}: {}", self.pattern(part)?));
                    }
                    return Ok(format!(
                        "{} {{ {} }}",
                        self.program.types.external_name(parent),
                        fields.join(", ")
                    ));
                }
                if !parent.is_local()
                    && let [inner] = parts
                {
                    if self.tcx.is_lang_item(parent, crate::LangItem::OptionSome)
                        && let ty::Adt(def, args) = self.check.pat_ty(pat).kind()
                        && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                        && args.len() == 1
                        && crate::types::mutable_unit(args.type_at(0))
                    {
                        inner.walk(|part| {
                            if let PatKind::Binding(_, key, _, None) = part.kind
                                && crate::types::mutable_unit(
                                    self.check.instantiate(self.check.node_type(key)),
                                )
                            {
                                self.unit_view_locals.insert(key);
                            }
                            true
                        });
                    }
                    return Ok(format!(".{variant}({})", self.pattern(inner)?));
                }
                if self.tcx.def_kind(parent) != hir::def::DefKind::Variant
                    || (parts.is_empty() && dots.as_opt_usize().is_none())
                {
                    return Err("tuple constructor pattern".into());
                }
                // Tuple variants use named fields in the generated enum. A
                // rest pattern omits the fields rustc permits dropping; fields
                // after it count back from the end of the variant.
                if parts.is_empty() {
                    return Ok(format!(".{} {{ .. }}", ident(variant)));
                }
                let enum_id = self.tcx.parent(parent);
                let arity = self
                    .tcx
                    .adt_def(enum_id)
                    .variant_with_id(parent)
                    .fields
                    .len();
                let rest = dots.as_opt_usize();
                let mut fields = Vec::new();
                for (index, part) in parts.iter().enumerate() {
                    let field = match rest {
                        Some(position) if index >= position => arity - (parts.len() - index),
                        _ => index,
                    };
                    fields.push(format!("field{field}: {}", self.pattern(part)?));
                }
                let rest = if rest.is_some() { ", .." } else { "" };
                Ok(format!(
                    ".{} {{ {}{} }}",
                    ident(variant),
                    fields.join(", "),
                    rest
                ))
            }
            PatKind::Expr(p) => match p.kind {
                PatExprKind::Lit { ref lit, negated } => {
                    if wide_int(self.check.pat_ty(pat)) {
                        wide_pattern_literal(lit, negated)
                    } else {
                        Ok(format!(
                            "{}{}",
                            if negated { "-" } else { "" },
                            literal(lit)?
                        ))
                    }
                }
                PatExprKind::Path(ref path) => {
                    let id = self
                        .check
                        .qpath_res(path, p.hir_id)
                        .opt_def_id()
                        .ok_or("pattern path")?;
                    if matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..)) {
                        return Ok(format!(
                            ".{}",
                            ident(self.tcx.item_name(self.tcx.parent(id)))
                        ));
                    }
                    if !matches!(
                        self.tcx.def_kind(id),
                        hir::def::DefKind::Const | hir::def::DefKind::AssocConst
                    ) {
                        return Err("constant pattern".into());
                    }
                    let value = self.constant(self.resolve(id, p.hir_id))?;
                    let ty = self.check.pat_ty(pat);
                    // These constants lower to Blood literal patterns (a pair
                    // of u64 literals for wide integers). A fresh guard binding
                    // here would be absent from the sibling alternatives.
                    if self.or_pattern_depth.get() != 0
                        && (ty.is_integral() || ty.is_char() || ty.is_bool())
                    {
                        return Ok(value);
                    }
                    let name =
                        self.unique_local(format!("baConst{}", pat.hir_id.local_id.as_u32()));
                    let tests = self.structural_equality(&name, ty, &value)?;
                    self.pattern_guards.borrow_mut().extend(tests);
                    Ok(name)
                }
            },
            PatKind::Struct(ref path, fields, rest) => {
                let resolved = self.check.qpath_res(path, pat.hir_id).opt_def_id();
                let self_struct = || {
                    if let ty::Adt(def, _) = self.check.pat_ty(pat).kind()
                        && def.did().is_local()
                        && def.is_struct()
                    {
                        Some(def.did())
                    } else {
                        None
                    }
                };
                let id = match resolved {
                    Some(id) => id,
                    None => self_struct().ok_or("pattern constructor")?,
                };
                let kind = self.tcx.def_kind(id);
                let ctor = if kind == hir::def::DefKind::Variant {
                    format!(".{}", ident(self.tcx.item_name(id)))
                } else {
                    let parent = self.tcx.parent(id);
                    if self.tcx.def_kind(parent) == hir::def::DefKind::Variant {
                        format!(".{}", ident(self.tcx.item_name(parent)))
                    } else if matches!(
                        kind,
                        hir::def::DefKind::Struct | hir::def::DefKind::Ctor(..)
                    ) {
                        let owner = if kind == hir::def::DefKind::Struct {
                            id
                        } else {
                            parent
                        };
                        // Irrefutable plain struct destructuring is exact
                        // either way: the fields named here are the ones read.
                        self.program.types.name(owner)?
                    } else {
                        return Err("struct pattern outside a variant".into());
                    }
                };
                let mut parts = Vec::new();
                for field in fields {
                    if field
                        .ident
                        .as_str()
                        .starts_with(|c: char| c.is_ascii_digit())
                    {
                        return Err("tuple fields in a struct pattern".into());
                    }
                    parts.push(format!(
                        "{}: {}",
                        ident(field.ident),
                        self.pattern(field.pat)?
                    ));
                }
                if rest.is_some() {
                    parts.push("..".into());
                }
                Ok(format!("{ctor} {{ {} }}", parts.join(", ")))
            }
            // The unit type has exactly one value, so matching it against a
            // wildcard is exact rather than a lossy approximation.
            PatKind::Tuple(fields, ..) if fields.is_empty() => Ok("_".into()),
            _ => Err("pattern".into()),
        }
    }

    fn box_replacement_target<'x>(&self, place: &'x Expr<'tcx>) -> Option<&'x Expr<'tcx>> {
        match place.kind {
            E::Unary(UnOp::Deref, inner)
                if self
                    .program
                    .types
                    .boxed_value(self.check.expr_ty(inner).peel_refs())
                    .is_some() =>
            {
                Some(inner)
            }
            E::DropTemps(inner) | E::Use(inner, _) => self.box_replacement_target(inner),
            _ => None,
        }
    }

    // Replacing the whole payload of an owned Box does not need an empty
    // intermediate state: the old payload is inaccessible and represented box
    // payloads have no observable Drop. Evaluating the value before the stable
    // place also matches Rust's assignment order.
    fn box_replacement(&mut self, place: &'tcx Expr<'tcx>, value: &'tcx Expr<'tcx>) -> Code {
        let Some(target) = self.box_replacement_target(place) else {
            return Err("not a Box replacement".into());
        };
        let boxed = self.check.expr_ty(target).peel_refs();
        let Some(inner) = self.program.types.boxed_value(boxed) else {
            return Err("mutable Box dereference".into());
        };
        if self.check.expr_ty(place) != inner {
            return Err("Box replacement type".into());
        }
        let mut setup = Vec::new();
        self.suppress_box_copy = true;
        let target = self.exclusive_place(target, &mut setup);
        self.suppress_box_copy = false;
        let Some(target) = target? else {
            return Err("mutable Box place".into());
        };
        if !setup.is_empty() {
            return Err("computed mutable Box place".into());
        }
        let rhs = self.unique_local(format!("baBoxRhs{}", place.hir_id.local_id.as_u32()));
        let inner_ty = self.ty(inner)?;
        Ok(block(&[
            format!("let {rhs}: {inner_ty} = {}", self.value(value)?),
            format!("{target}.set(move {rhs})"),
        ]))
    }

    // Open a directly owned Box only for the field operation. The RHS of
    // an assignment can itself take this field or replace the entire box.
    fn boxed_option_field(
        &mut self,
        place: &'tcx Expr<'tcx>,
        op: BoxFieldOp<'tcx>,
    ) -> Code {
        let E::Field(base, field) = place.kind else {
            return Err("mutable Box dereference".into());
        };
        let boxed = self.branch_box(base).ok_or("mutable Box dereference")?;
        let option = self.check.expr_ty(place);
        let Some(inner) = self.program.types.boxed_value(boxed) else {
            return Err("mutable Box dereference".into());
        };
        if self.expr_local(base).is_none()
            || !self.box_copy_adjustment(base)
            || field.as_str().starts_with(|c: char| c.is_ascii_digit())
            || self.check.expr_ty_adjusted(base) != inner
            || !inner.ty_adt_def().is_some_and(|def| def.is_struct() && def.did().is_local())
            || self.program.types.is_partial_view(inner)
            || !matches!(option.kind(), ty::Adt(def, args)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                && args.type_at(0) == boxed)
        {
            return Err("mutable Box dereference".into());
        }
        let serial = place.hir_id.local_id.as_u32();
        let node = self.unique_local(format!("baBoxNode{serial}"));
        let packed = self.program.types.binary_edge(inner, field.name);
        if packed.is_none() && matches!(inner.kind(), ty::Adt(_, args) if !args.is_empty()) {
            return Err("recursive generic Box needs a packed field".into());
        }
        let target = format!("{node}.{}", ident(field));
        let mut lines = Vec::new();
        let update = if let BoxFieldOp::Replace(rhs) = op {
            let value = self.unique_local(format!("baBoxRhs{serial}"));
            let option_ty = self.ty(option)?;
            lines.push(format!("let {value}: {option_ty} = {}", self.value(rhs)?));
            if let Some(tree) = packed {
                let item = self.tree_item(inner)?;
                format!("{target} = {}<{item}>(move {value})", tree.pack)
            } else {
                format!("{target} = move {value}")
            }
        } else if let Some(tree) = packed {
            let item = self.tree_item(inner)?;
            format!("{}<{item}>(mut {target})", tree.open)
        } else {
            self.take_option_place(serial, option, &target)?
        };
        let previous = std::mem::replace(&mut self.suppress_box_copy, true);
        let owner = self.exclusive_place(base, &mut lines);
        self.suppress_box_copy = previous;
        let owner = owner?.ok_or("mutable Box place")?;
        lines.push(format!("let {node}: {} = {owner}.take()", self.ty(inner)?));
        if let BoxFieldOp::Borrow { binding, call } = op {
            let tree = packed.ok_or("mutable branch requires a packed field")?;
            let item = self.tree_item(inner)?;
            // Repack before restoring the Box on both success and error.
            // Leave the invocation last so Result capture sees the call.
            lines.push(format!("let {binding} = {update}"));
            lines.push(format!(
                "defer {{ {target} = {}<{item}>(move {binding}); {owner}.set(move {node}) }}",
                tree.pack
            ));
            lines.push(call);
        } else {
            lines.push(format!("defer {owner}.set(move {node})"));
            lines.push(update);
        }
        Ok(block(&lines))
    }

    // Snapshot-based updates require a stable path to the same Box at writeback.
    fn boxed_array_target(&mut self, base: &'tcx Expr<'tcx>, element: Ty<'tcx>) -> Code {
        if !self.local_field_place(base)
            || !self.box_copy_adjustment(base)
            || wide_int(element)
            || matches!(base.kind, E::Field(parent, _) if self.box_write_place(parent))
            || !(element.is_numeric() || element.is_bool() || element.is_char())
        {
            return Err("mutable Box dereference".into());
        }
        let previous = std::mem::replace(&mut self.suppress_box_copy, true);
        let mut setup = Vec::new();
        let target = self.exclusive_place(base, &mut setup);
        self.suppress_box_copy = previous;
        let target = target?.ok_or("mutable Box place")?;
        if !setup.is_empty() {
            return Err("computed mutable Box place".into());
        }
        Ok(target)
    }

    // An indexed write to a boxed array evaluates the RHS, then the index.
    // Both can mutate the array, so only read the snapshot after both finish.
    fn box_array_write(&mut self, place: &'tcx Expr<'tcx>, value: &'tcx Expr<'tcx>) -> Code {
        let E::Index(base, index, _) = place.kind else {
            return Err("mutable Box dereference".into());
        };
        let element = self.check.expr_ty(place);
        if !self.snapshot_index(base, index, element) {
            return Err("mutable Box dereference".into());
        }
        let target = self.boxed_array_target(base, element)?;
        let n = place.hir_id.local_id.as_u32();
        let rhs = self.unique_local(format!("baBoxRhs{n}"));
        let at = self.unique_local(format!("baBoxIndex{n}"));
        let array = self.unique_local(format!("baBoxArray{n}"));
        Ok(block(&[
            format!("let {rhs}: {} = {}", self.ty(element)?, self.value(value)?),
            format!("let {at}: u64 = {}", self.expr(index)?),
            format!("let {array} = {target}.get()"),
            format!("{array}[{at}] = {rhs}"),
            format!("{target}.set(move {array})"),
        ]))
    }

    // Both plain and primitive compound assignments evaluate the RHS before
    // the place. Hold it across the loan call, then project from the same
    // single-element view used for a method receiver.
    fn loan_field_assignment(
        &mut self,
        place: &'tcx Expr<'tcx>,
        op: &str,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Field(mut base, _) = place.kind else {
            return Ok(None);
        };
        loop {
            if self.check.expr_adjustments(base).iter().any(|adj| {
                !matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Builtin))
            }) {
                return Ok(None);
            }
            match base.kind {
                E::Field(parent, _) => base = parent,
                _ => break,
            }
        }
        if matches!(base.kind, E::Index(..))
            && op == "="
            && self.closed_copy(self.check.expr_ty(place))
            && let Some((binding, field)) = self.projected_slot_field(place, &[])?
        {
            let rhs = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
            return Ok(Some(block(&[
                format!("let {rhs}: {} = {}", self.ty(self.check.expr_ty(place))?, self.value(value)?),
                binding,
                format!("{field} = {rhs}"),
            ])));
        }
        let ty = self.check.expr_ty(place);
        if !matches!(base.kind, E::Call(..) | E::MethodCall(..))
            || ty.has_non_region_param()
            || self.program.types.borrowed(ty)
            || !self.program.types.is_copy(ty)
            || (op != "=" && !ty.is_numeric())
        {
            return Ok(None);
        }
        // A literal expect message is effect-free. Capture the RHS before
        // checking the length, since the RHS can resize the same vector.
        if op == "="
            && let E::MethodCall(_, lookup, args, _) = base.kind
            && let Some(id) = self.check.type_dependent_def_id(base.hir_id)
            && self.is_option_method(id)
            && matches!((self.tcx.item_name(id).as_str(), args),
                ("unwrap", []) | ("expect", [Expr { kind: E::Lit(_), .. }]))
            && let Some((owner, target)) = self.mutable_slice_end(lookup)?
        {
            let rhs = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
            let mut lines = vec![
                format!("let {rhs}: {} = {}", self.ty(ty)?, self.value(value)?),
                format!("assert {owner}.len() > 0"),
            ];
            self.loan_receivers.insert(base.hir_id, target);
            let lhs = self.expr(place);
            self.loan_receivers.remove(&base.hir_id);
            lines.push(format!("{} = {rhs}", lhs?));
            lines.extend(self.assignment_writebacks(place));
            return Ok(Some(block(&lines)));
        }
        let Some((name, extraction, writeback, direct)) = self.mutable_loan_receiver(base, &[])?
        else {
            return Ok(None);
        };
        let rhs = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
        let input = match op {
            "<<=" | ">>=" => self.shift_count(ty, value)?,
            _ => self.value(value)?,
        };
        let mut lines = vec![
            format!("let {rhs}: {} = {input}", self.ty(ty)?),
            format!("let {name} = {extraction}"),
        ];
        if !writeback.is_empty() {
            lines.push(format!("defer {writeback}"));
        }
        let target = direct.unwrap_or_else(|| format!("{name}[0]"));
        self.loan_receivers.insert(base.hir_id, target);
        let lhs = self.expr(place);
        self.loan_receivers.remove(&base.hir_id);
        lines.push(format!("{} {op} {rhs}", lhs?));
        Ok(Some(block(&lines)))
    }

    fn computed_mutable_slice_index(
        &mut self,
        place: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String, String, String)>, String> {
        let E::Index(base, index, _) = place.kind else {
            return Ok(None);
        };
        if !crate::types::mutable_slice(self.check.expr_ty(base)) || self.place_root(base).is_some()
        {
            return Ok(None);
        }
        let n = place.hir_id.local_id.as_u32();
        let view = self.unique_local(format!("baMutPlace{n}"));
        let view_ty = self
            .program
            .types
            .signature_type(self.check.expr_ty(base))?;
        let base = self.expr(base)?;
        let index = self.expr(index)?;
        Ok(Some((view, view_ty, base, index)))
    }

    /// Rust runs the right side of an assignment before the operands of the
    /// place. Blood runs them in source order, which only matters when the
    /// right side can change what the place reads.
    fn assigns_value_first(&self, place: &'tcx Expr<'tcx>, value: &'tcx Expr<'tcx>) -> bool {
        let mut left = EffectScan::new(&self.check);
        intravisit::Visitor::visit_expr(&mut left, place);
        let mut right = EffectScan::new(&self.check);
        intravisit::Visitor::visit_expr(&mut right, value);
        left.computed
            && right.effects
            && (left.effects || right.closure || !left.locals.is_disjoint(&right.locals))
    }

    /// Whether nothing that could change a value runs in expr before it reads key.
    fn evaluates_first(&self, expr: &Expr<'_>, key: hir::HirId) -> bool {
        let first = |parts: Vec<&Expr<'_>>| {
            parts
                .into_iter()
                .find(|part| !matches!(part.kind, E::Lit(_)) && !self.other_local(part, key))
                .is_some_and(|part| self.evaluates_first(part, key))
        };
        match expr.kind {
            E::Path(ref path) => {
                matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(id) if id == key)
            }
            E::MethodCall(_, recv, args, _) => first(std::iter::once(recv).chain(args).collect()),
            E::Call(callee, args) => {
                matches!(callee.kind, E::Path(_)) && first(args.iter().collect())
            }
            E::Binary(_, x, y) => first(vec![x, y]),
            E::Tup(parts) => first(parts.iter().collect()),
            E::Unary(_, x)
            | E::Cast(x, _)
            | E::DropTemps(x)
            | E::AddrOf(_, _, x)
            | E::Field(x, _)
            | E::Match(x, ..)
            | E::If(x, ..) => self.evaluates_first(x, key),
            E::Loop(loop_block, ..) => match loop_block.expr {
                Some(inner) => self.evaluates_first(inner, key),
                None => false,
            },
            E::Let(binding) => self.evaluates_first(binding.init, key),
            _ => false,
        }
    }

    fn other_local(&self, expr: &Expr<'_>, key: hir::HirId) -> bool {
        matches!(expr.kind, E::Path(ref path)
            if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(id) if id != key))
    }

    // Exact pure single-instruction floating-point operations. Only direct
    // local places are accepted: a computed asm place would be evaluated once
    // in Rust but could be duplicated by a naive read-write expansion.
    fn pure_float_asm(
        &mut self,
        asm: &'tcx hir::InlineAsm<'tcx>,
    ) -> Result<Option<String>, String> {
        if !matches!(asm.asm_macro, AsmMacro::Asm) {
            return Ok(None);
        }
        let required = InlineAsmOptions::PURE | InlineAsmOptions::NOMEM | InlineAsmOptions::NOSTACK;
        if asm.options != required {
            return Ok(None);
        }
        let mut template = String::new();
        for piece in asm.template {
            match piece {
                InlineAsmTemplatePiece::String(text) => template.push_str(text),
                InlineAsmTemplatePiece::Placeholder {
                    operand_idx,
                    modifier,
                    ..
                } => match modifier {
                    Some(modifier) => template.push_str(&format!("{{{operand_idx}:{modifier}}}")),
                    None => template.push_str(&format!("{{{operand_idx}}}")),
                },
            }
        }
        let op = match template.as_str() {
            "sqrtss {0}, {0}" => ("sqrt", "xmm_reg", self.tcx.types.f32, 1),
            "sqrtsd {0}, {0}" => ("sqrt", "xmm_reg", self.tcx.types.f64, 1),
            "fsqrt {0:s}, {0:s}" => ("sqrt", "vreg", self.tcx.types.f32, 1),
            "fsqrt {0:d}, {0:d}" => ("sqrt", "vreg", self.tcx.types.f64, 1),
            "frintn {0:s}, {0:s}" => ("rint", "vreg", self.tcx.types.f32, 1),
            "frintn {0:d}, {0:d}" => ("rint", "vreg", self.tcx.types.f64, 1),
            "fmadd {0:s}, {0:s}, {1:s}, {2:s}" => ("fma", "vreg", self.tcx.types.f32, 3),
            "fmadd {0:d}, {0:d}, {1:d}, {2:d}" => ("fma", "vreg", self.tcx.types.f64, 3),
            _ => return Ok(None),
        };
        let (name, class, float, inputs) = op;
        let direct_local = |expr: &Expr<'tcx>| {
            matches!(expr.kind, E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)))
        };
        let check_reg =
            |reg: &hir::InlineAsmRegOrRegClass| reg.reg_class().name().as_str() == class;
        let result = match (name, inputs, asm.operands) {
            (
                "sqrt",
                1,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg,
                            late: false,
                            expr,
                        },
                        _,
                    ),
                ],
            ) if check_reg(reg) && self.check.expr_ty(expr) == float && direct_local(expr) => {
                let place = self.expr(expr)?;
                format!("{place} = {place}.sqrt()")
            }
            (
                "rint",
                1,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg,
                            late: false,
                            expr,
                        },
                        _,
                    ),
                ],
            ) if check_reg(reg) && self.check.expr_ty(expr) == float && direct_local(expr) => {
                let place = self.expr(expr)?;
                format!("{place} = {place}.round_ties_even()")
            }
            (
                "fma",
                3,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg: xreg,
                            late: false,
                            expr: x,
                        },
                        _,
                    ),
                    (hir::InlineAsmOperand::In { reg: yreg, expr: y }, _),
                    (hir::InlineAsmOperand::In { reg: zreg, expr: z }, _),
                ],
            ) if check_reg(xreg)
                && check_reg(yreg)
                && check_reg(zreg)
                && self.check.expr_ty(x) == float
                && self.check.expr_ty(y) == float
                && self.check.expr_ty(z) == float
                && direct_local(x)
                && direct_local(y)
                && direct_local(z) =>
            {
                let x = self.expr(x)?;
                let y = self.expr(y)?;
                let z = self.expr(z)?;
                format!("{x} = {x}.fma({y}, {z})")
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }

    // The verified cursor body has one local for the index and one for the
    // exclusive RefCell guard. Reuse normal overflow and witness lowering.
    pub(crate) fn cursor_increment(&mut self, add: &'tcx Expr<'tcx>) -> Code {
        let E::Binary(_, index, _) = add.kind else {
            return Err("cursor index".into());
        };
        self.expr_substitutions.insert(index.hir_id, "index".into());
        self.expr(add)
    }

    pub(crate) fn cursor_operation(&mut self, call: &'tcx Expr<'tcx>) -> Code {
        let E::MethodCall(_, guard, [index], _) = call.kind else {
            return Err("cursor operation".into());
        };
        self.temporary_loan_roots.insert(guard.hir_id, "state".into());
        self.expr_substitutions.insert(index.hir_id, "index".into());
        self.expr(call)
    }

    pub fn rc_loan_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        loan: &crate::types::views::RcLoan,
    ) -> Code {
        let owner = &self.program.functions[&self.key].params[0].0;
        let state = self.unique_local("baState".to_owned());
        if let Some(guard) = loan.forwarded_guard {
            if self.key.args.is_some() {
                return Err("cell loan requires the host's generic entry point".into());
            }
            self.temporary_loan_roots.insert(guard, state.clone());
        }
        if let Some((site, method)) = loan.iterator_call {
            if self.key.args.is_some() {
                return Err("iterator loan requires the host's generic entry point".into());
            }
            let tr = self.tcx.trait_of_assoc(method).ok_or("iterator loan trait")?;
            let name = self.tcx.item_name(method);
            let cursor = self.check.node_args(site).type_at(0);
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, tr, [cursor]));
            self.iterator_primitive(tr, method, name.as_str());
            let witness = crate::types::trait_name(self.tcx, tr);
            let mode = if loan.exclusive { "mut " } else { "" };
            self.expr_substitutions.insert(site, format!("{witness}.{name}({mode}{state})"));
        }
        for (site, projection) in &loan.projections {
            self.expr_substitutions
                .insert(*site, format!("{state}.{projection}"));
        }
        let E::Block(root, _) = body.value.kind else {
            return Err("expected a scoped Rc loan".into());
        };
        // The guard statement is skipped. Use its id for returns only,
        // so an assignment through the guard cannot release it early.
        if loan.exclusive && let Some(stmt) = loan.guard_stmt {
            self.writebacks.push(ActiveWriteback {
                key: stmt,
                store: format!("{owner} = .Some(move {state})"),
            });
        }
        let mut lines = self.statement_lines(root)?;
        let mut result = None;
        if let Some(tail) = root.expr {
            let value = self.expr(tail)?;
            if loan.exclusive && !self.check.expr_ty(tail).is_unit() {
                let poll = self.unique_local("baPoll".to_owned());
                lines.push(format!("let {poll} = {value}"));
                result = Some(poll);
            } else {
                lines.push(value);
            }
        }
        let mode = if loan.exclusive {
            if loan.guard_stmt.is_some() {
                self.writebacks.pop();
            }
            lines.push(format!("{owner} = .Some(move {state})"));
            lines.extend(result);
            "move "
        } else {
            ""
        };
        let arms = block(&[
            format!(".Some({state}) => {},", block(&lines)),
            ".None => { assert false },".into(),
        ]);
        Ok(block(&[format!("match {mode}{owner} {arms}")]))
    }

    // A view used only by the following call can own the local for the
    // duration of the reborrow. Return the field to the same binding before
    // any subsequent statement. Rust excludes access to the owner during
    // the loan and the view has no destructor or other non-scalar fields.
    fn scoped_view_call(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        index: usize,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Result<Option<Vec<String>>, String> {
        let Some(init) = local.init else { return Ok(None) };
        let E::Struct(_, fields, hir::StructTailExpr::None) = init.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(init);
        let types = &self.program.types;
        let Some(loan) = types.exclusive_loan(ty) else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind else {
            return Ok(None);
        };
        let Some(hir::Stmt { kind: StmtKind::Semi(call), .. }) = block.stmts.get(index + 1) else {
            return Ok(None);
        };
        let E::Call(fun, args) = call.kind else { return Ok(None) };
        if local.els.is_some() || !self.check.expr_ty(call).is_unit()
            || !matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _) if id.is_local())
        {
            return Ok(None);
        }
        let check = &self.check;
        let plain_borrow = |arg: &Expr<'tcx>| {
            check.expr_ty(arg) == check.expr_ty_adjusted(arg)
                && check.expr_adjustments(arg).iter().all(|adj| {
                    matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_))
                })
        };
        // Other arguments cannot provide another loan that could be
        // exchanged with this one or retain it after the call.
        let mut borrowed = false;
        for arg in args {
            let E::AddrOf(hir::BorrowKind::Ref, mode, place) = arg.kind else {
                return Ok(None);
            };
            let Some(binding) = self.expr_local(place) else { return Ok(None) };
            if !plain_borrow(arg) {
                return Ok(None);
            }
            if binding == key {
                if borrowed || mode != hir::Mutability::Mut {
                    return Ok(None);
                }
                borrowed = true;
            } else if mode == hir::Mutability::Mut && types.borrowed(check.expr_ty(place)) {
                return Ok(None);
            }
        }
        let mut scan = KeyUseScan { check: &self.check, key, found: false };
        for stmt in &block.stmts[index + 2..] {
            intravisit::Visitor::visit_stmt(&mut scan, stmt);
        }
        if let Some(tail) = block.expr {
            intravisit::Visitor::visit_expr(&mut scan, tail);
        }
        if !borrowed || scan.found {
            return Ok(None);
        }
        let Some(field) = fields.iter().find(|field| field.ident.name == loan) else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, owner) = field.expr.kind else {
            return Ok(None);
        };
        let Some(source) = self.expr_local(owner) else { return Ok(None) };
        let target = check.expr_ty(owner);
        if !matches!(self.tcx.parent_hir_node(source), hir::Node::LetStmt(_))
            || target.is_ref()
            || types.is_partial_view(target)
            || !types.snapshot_cloneable_data(target)
            || !plain_borrow(field.expr)
            || !check.expr_adjustments(owner).is_empty()
        {
            return Ok(None);
        }
        let slot = self.expr(owner)?;
        let name = self.local_name(key);
        let restore = format!("{slot} = move {name}.{}", ident(field.ident));
        let mut entries = Vec::new();
        for field in fields {
            let label = ident(field.ident);
            let value = if field.ident.name == loan {
                format!("move {slot}")
            } else {
                if !matches!(field.expr.kind, E::Path(_) | E::Lit(_)) {
                    return Ok(None);
                }
                self.expr(field.expr)?
            };
            entries.push(format!("{label}: {value}"));
        }
        let view = types.partial_view_type(ty)?;
        self.bindings.insert(key, name.clone());
        Ok(Some(vec![
            format!("let {name}: {view} = {view} {{ {} }}", entries.join(", ")),
            self.expr(call)?,
            restore,
        ]))
    }

    fn statement_lines(&mut self, b: &'tcx hir::Block<'tcx>) -> Result<Vec<String>, String> {
        // The unsafe keyword itself does not change evaluation. Operations that
        // require unsafe proof still have to lower through an exact or safely
        // refined form below; unknown raw memory, volatile and assembly forms
        // remain errors.
        let mut lines = Vec::new();
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if let E::Block(root, _) = body.value.kind
            && b.hir_id == root.hir_id
        {
            for (index, param) in body.params.iter().enumerate() {
                if matches!(param.pat.kind, PatKind::Slice(_, None, [])) {
                    let name = self.program.functions[&self.key].params[index].0.clone();
                    self.bind_parts(param.pat, &name, &mut lines)?;
                }
                if matches!(param.pat.kind, PatKind::Tuple(..) | PatKind::TupleStruct(..))
                    || matches!(param.pat.kind, PatKind::Ref(inner, ..) if matches!(inner.kind, PatKind::Tuple(..) | PatKind::TupleStruct(..)))
                {
                    let pat = self.tuple_binding(param.pat, true)?;
                    let (name, ty) = &self.program.functions[&self.key].params[index];
                    lines.push(format!("let {pat}: {ty} = {name}"));
                }
                if let PatKind::Binding(hir::BindingMode::MUT, key, _, _) = param.pat.kind
                    && self.program.functions[&self.key].byte_cursor_input != Some(index)
                    && !(index == 0 && self.program.functions[&self.key].result_loan.is_some())
                    && !(index == 0 && self.program.functions[&self.key].staged_reader.as_ref()
                        .is_some_and(|reader| reader.wraps()))
                    // Keep a moved owner as the declared lender. A
                    // shadow binding would end the input loan on early Err.
                    && !self.program.functions[&self.key].field_slice.as_ref()
                        .is_some_and(|view| view.consumed() || view.owned_prefix())
                    && !self.check.pat_ty(param.pat).is_ref()
                    && !matches!(
                        self.check.raw.pat_ty(param.pat).kind(),
                        ty::Param(param_ty)
                            if self.program.functions[&self.key]
                                .callables
                                .contains_key(&param_ty.index)
                    )
                {
                    let local = self.local_name(key);
                    let source = &self.program.functions[&self.key].params[index].0;
                    let writer = self.program.functions[&self.key].staged_writer.as_ref()
                        .filter(|writer| index == 0 && writer.owned.is_some());
                    let mode = if (self.program.functions[&self.key].cursor_loop.is_some() || writer.is_some())
                        && self.program.functions[&self.key].owned.contains(&index)
                    { "move " } else { "" };
                    lines.push(format!("let {local} = {mode}{source}"));
                    if let Some(writer) = writer {
                        self.drop_writer(writer, &local, &mut lines);
                    }
                    self.bindings.insert(key, local);
                }
            }
        }
        let mut scope: Option<projected_slice::SliceScope> = None;
        let mut branch_writeback: Option<(usize, String)> = None;
        let mut statements = b.stmts.iter().enumerate();
        while let Some((statement_index, stmt)) = statements.next() {
            if let StmtKind::Let(local) = stmt.kind
                && let Some(reader) = self.program.functions[&self.key].optional_reader.as_ref()
                && let Some(&key) = reader.steps.get(&local.hir_id)
            {
                let owner = &self.program.functions[&self.key].params[0].0;
                let name = self.local_name(key);
                if reader.factory_output().is_some() {
                    let init = self.expr(local.init.ok_or("reader construction")?)?;
                    lines.push(format!("let {name}: u64 = {init}"));
                    continue;
                }
                let value = self.unique_local("baReaderToken".into());
                let otherwise = self.statements(local.els.ok_or("reader fallback")?)?;
                lines.push(format!("let {name}: u64 = match {owner}.reader {{ .Some({value}) => {value}, .None => {otherwise} }}"));
                continue;
            }
            if scope.is_none() && branch_writeback.is_none()
                && self.png_stream(b, statement_index, &mut lines)?
            {
                break;
            }
            if let Some(writer) = &self.program.functions[&self.key].staged_writer
                && self.writer_step(writer, stmt.hir_id, &mut lines)?
            {
                continue;
            }
            if let Some(step) = self.program.functions[&self.key].staged_reader.as_ref()
                .and_then(|reader| reader.step(stmt.hir_id))
            {
                self.reader_step(step, &mut lines)?;
                continue;
            }
            if scope.as_ref().is_some_and(|s| s.end == statement_index) {
                scope.take().unwrap().finish(&mut lines);
            }
            if branch_writeback.as_ref().is_some_and(|(end, _)| *end <= statement_index) {
                lines.push(branch_writeback.take().unwrap().1);
            }
            match stmt.kind {
                StmtKind::Let(local) => {
                    if let Some(step) = self.tiff_planes(&b.stmts[statement_index..]) {
                        lines.extend(step?);
                        statements.next();
                        continue;
                    }
                    if self.split_initialization(local, &mut lines)? {
                        continue;
                    }
                    if let Some(set) = self.borrowed_set_local(b, local)? {
                        lines.push(set);
                        continue;
                    }
                    if let Some(assignment) = self.prefixed_collect(b, statement_index, local) {
                        lines.push(assignment?);
                        statements.next();
                        continue;
                    }
                    if self.successor_binding(local, &mut lines)? {
                        continue;
                    }
                    if let Some(step) = self.start_cursor(local) {
                        lines.extend(step);
                        continue;
                    }
                    if let Some(step) = self.rev_zip_inner_next(local)? {
                        lines.extend(step);
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind
                        && self.prefix_binding(b, key, init, &mut lines)?
                    {
                        continue;
                    }
                    if !self.program.types.map_trees.is_empty()
                        && self.indexed_map_cursor(b, local, &mut lines)?
                    {
                        continue;
                    }
                    if statement_index + 1 == b.stmts.len()
                        && let Some(selected) = self.selected_slot(b)
                    {
                        lines.push(self.emit_selected_slot(selected)?);
                        continue;
                    }
                    if statement_index + 1 == b.stmts.len()
                        && let Some(tail) = b.expr
                        && let Some(code) = self.take_projected_slot(b, local, tail)?
                    {
                        self.expr_substitutions.insert(tail.hir_id, code);
                        continue;
                    }
                    if let Some(code) = self.flattened_slice_zip(b, local)? {
                        lines.push(code);
                        continue;
                    }
                    if let Some(code) = self.bound_projected_zip(b, statement_index, local)? {
                        lines.push(code);
                        statements.next();
                        statements.next();
                        continue;
                    }
                    if self.projected_slice_pair(b, statement_index, local, &mut lines)? {
                        statements.next();
                        continue;
                    }
                    if self.projected_write_target(b, statement_index, local, &mut lines)? {
                        continue;
                    }
                    if let Some(call) = self.scoped_view_call(b, statement_index, local)? {
                        lines.extend(call);
                        statements.next();
                        continue;
                    }
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(_, key, _, None) = local.pat.kind
                        && let Some((receiver, selector, pairs)) =
                            self.branch_scoped_loan_shape(init)
                    {
                        // The selector is materialized once before the
                        // extraction: re-evaluating it at writeback time
                        // could observe a mutation performed through the
                        // loan itself and restore the rows into the wrong
                        // child. The Rust call evaluates it exactly once at
                        // the projection, so binding it here is identical.
                        let sel_name = self.unique_local(format!(
                            "baBranchSel{}",
                            key.local_id.as_u32()
                        ));
                        let sel_value = self.expr(selector).map_err(|cause| {
                            format!("branch scoped loan selector: {cause}")
                        })?;
                        let extraction = self
                            .branch_take_unwrap_emission(init, receiver, &sel_name, &pairs)
                            .map_err(|cause| format!("branch scoped loan: {cause}"))?;
                        if branch_writeback.is_some() {
                            return Err("overlapping branch loans".into());
                        }
                        let end = self.branch_loan_end(b, statement_index, key, receiver)?;
                        let name = self.local_name(key);
                        let restore = self.branch_scoped_writeback(
                            key.local_id.as_u32(), &name, receiver, &sel_name, &pairs,
                        )?;
                        lines.push(format!("let {sel_name} = {sel_value}"));
                        lines.push(format!("let {name} = {extraction}"));
                        self.erased_boxes.insert(key);
                        branch_writeback = Some((end, restore));
                        continue;
                    }
                    // The entry match already acquired this guard.
                    if self.program.functions[&self.key]
                        .rc_loan
                        .as_ref()
                        .and_then(|loan| loan.guard_stmt)
                        == Some(stmt.hir_id)
                    {
                        continue;
                    }
                    if let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind
                        && let Some(init) = local.init
                        && local.els.is_none()
                        && self.decimal_new(init)
                        && self.decimal_scratch_only(b, key)
                    {
                        self.decimal_buffers.insert(key);
                        continue;
                    }
                    // A temporary holding the single mutable result of
                    // `iter_mut().find` has no runtime representation of its
                    // own. When the immediately following statement is the
                    // if-let that consumes it, defer the search to that
                    // conditional's indexed write-through lowering. There is
                    // no intervening statement, so the search still runs at
                    // exactly the Rust let boundary.
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && self.mutable_find_parts(init).is_some()
                        && match b.stmts.get(statement_index + 1).map(|next| next.kind) {
                            Some(StmtKind::Semi(next) | StmtKind::Expr(next)) => Some(next),
                            Some(StmtKind::Let(_) | StmtKind::Item(_)) => None,
                            None => b.expr,
                        }
                        .is_some_and(|next| {
                            let E::If(cond, ..) = next.kind else {
                                return false;
                            };
                            let E::Let(condition) = cond.kind else {
                                return false;
                            };
                            matches!(condition.init.kind, E::Path(ref path)
                                if self.check.qpath_res(path, condition.init.hir_id) == Res::Local(key))
                        })
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && self.let_unwrapped_payload(b, key, init, &mut lines)?
                    {
                        continue;
                    }
                    if let (Some(init), Some(fallback)) = (local.init, local.els)
                        && let Some(line) = self.mutable_split_end(b, local.pat, init, fallback)?
                    {
                        lines.push(line);
                        continue;
                    }
                    if let (Some(init), Some(fallback)) = (local.init, local.els)
                        && let Some(line) = self.let_mut_payload(b, local.pat, init, fallback)?
                    {
                        lines.push(line);
                        continue;
                    }
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind
                        && self.io_bytes_binding(b, key, init)?
                    {
                        continue;
                    }
                    let ty = self.check.pat_ty(local.pat);
                    if let Some(buffer) = &self.program.functions[&self.key].buffer
                        && local.init.is_some_and(|init| init.hir_id == buffer.init)
                    {
                        self.format_adapters.constructors.insert(buffer.init);
                        lines.push(format!("let {} = {} {{ {} }}", self.local_name(buffer.binding), buffer.ty, buffer.fields));
                        continue;
                    }
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = local.pat.kind
                        && (self.bind_directed_cursor(key, init, &mut lines)?
                            || self.bind_counted_loan(key, init, &mut lines)?
                            || self.bind_byte_order_slice(b, key, init, &mut lines)?
                            || self.bind_format_adapter(b, key, init, &mut lines)?)
                    {
                        continue;
                    }
                    // A nested vector stores rows independently of the
                    // borrowed inputs whose elements populate them.
                    if let Some(row) = self.program.types.vec_element(ty)
                        && let Some(element) = self.program.types.vec_element(row)
                        && matches!(element.kind(), ty::Param(_))
                        && self.tcx.type_is_copy_modulo_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id), element)
                    {
                        self.storable.insert(self.ty(element)?);
                        let storage = self.tcx.mk_args(&[element.into()]);
                        self.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
                    }
                    if !self.byte_cursors.is_empty()
                        && local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && matches!(self.check.expr_ty(init).kind(), ty::RawPtr(pointee, hir::Mutability::Not)
                            if matches!(pointee.kind(), ty::Uint(ty::UintTy::U8)))
                    {
                        let (source, offset) = self
                            .byte_constant_source(init)?
                            .ok_or("immutable byte source provenance")?;
                        let bound =
                            self.unique_local(format!("baSourceOffset{}", key.local_id.as_u32()));
                        lines.push(format!("let {bound}: i64 = {offset}"));
                        self.byte_const_sources.insert(key, (source, bound));
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                        && self.text_iterator(mode, key, init, &mut lines)?
                    {
                        continue;
                    }
                    if self.fmt_target.is_some()
                        && let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                        && matches!(self.check.pat_ty(local.pat).kind(), ty::Ref(_, sink, hir::Mutability::Mut)
                            if crate::types::fmt_sink(self.tcx, *sink))
                        && self.fmt_param_use(init)
                    {
                        self.fmt_aliases.insert(key);
                        continue;
                    }
                    if self.fmt_target.is_some()
                        && let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::MUT,
                            key,
                            _,
                            None,
                        ) = local.pat.kind
                        && !self.local_reassigned(b, key)
                        && let E::MethodCall(_, receiver, args, _) = init.kind
                        && let Some(id) = self.check.type_dependent_def_id(init.hir_id)
                        && !id.is_local()
                        && self.tcx.trait_of_assoc(id).is_none()
                        && self.fmt_param_use(receiver)
                        && matches!(self.tcx.item_name(id).as_str(), "debug_map" | "debug_struct")
                    {
                        let first = self.unique_local(format!("baFmtFirst{}", key.local_id.as_u32()));
                        let buf = self.fmt_buffer().unwrap();
                        lines.push(format!("let {first}: bool = true"));
                        let builder = match args {
                            [] => {
                                lines.push(format!("{buf}.push(\"{{\")"));
                                DebugBuilder::Map(first)
                            }
                            [label] => {
                                let name = self.expr(label)?;
                                lines.push(format!("{buf}.push({name})"));
                                DebugBuilder::Struct(first)
                            }
                            _ => return Err("fmt debug builder".into()),
                        };
                        self.fmt_debug_builders.insert(key, builder);
                        continue;
                    }
                    // The long-record derive binds the field names and
                    // values arrays before the finish call. The elements are
                    // literals and borrow-of-place chains without effects,
                    // so substituting the arrays at their single use is
                    // exact; a borrow binding is not representable.
                    if self.fmt_target.is_some()
                        && self
                            .tcx
                            .impl_of_assoc(self.id)
                            .is_some_and(|imp| self.tcx.is_automatically_derived(imp))
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, id, _, None) =
                            local.pat.kind
                    {
                        let mut inner = init;
                        while let E::AddrOf(_, _, next) = inner.kind {
                            inner = next;
                        }
                        if let E::Array(elements) = inner.kind
                            && elements.iter().all(|element| {
                                // Only literals and borrow-of-place chains:
                                // nothing with effects, so the substitution
                                // cannot reorder observable evaluation.
                                let mut cursor = element;
                                loop {
                                    match cursor.kind {
                                        E::Lit(..) => break true,
                                        E::AddrOf(_, _, next)
                                        | E::DropTemps(next)
                                        | E::Use(next, _) => cursor = next,
                                        E::Field(next, _) => cursor = next,
                                        E::Path(..) => break true,
                                        _ => break false,
                                    }
                                }
                            })
                        {
                            self.fmt_lets.insert(id, init);
                            continue;
                        }
                    }
                    // Moving a loan wrapper binding re-aliases the new local
                    // to the same borrowed place instead of copying it.
                    if let Some(init) = local.init
                        && let E::Path(ref path) = init.kind
                        && let Res::Local(src) = self.check.qpath_res(path, init.hir_id)
                        && self.wrapper_aliases.contains_key(&src)
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                        && local.els.is_none()
                    {
                        let place = self.wrapper_aliases[&src].clone();
                        self.wrapper_aliases.insert(key, place);
                        continue;
                    }
                    // A transparent loan wrapper binding does not materialize:
                    // the local is an alias of the borrowed place, exact because
                    // Rust forbids using the owner while the wrapper is alive.
                    if let Some(init) = local.init
                        && crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(init)).is_some()
                        && let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None) = local.pat.kind
                        && local.els.is_none()
                    {
                        if let Some(place) = self.wrapper_reborrow_place(init) {
                            let mut scan = LoanBindingScan {
                                lower: self,
                                key,
                                wrapper: true,
                                violation: false,
                            };
                            intravisit::Visitor::visit_block(&mut scan, b);
                            if scan.violation {
                                return Err("loan wrapper binding escape".into());
                            }
                            let root = self.place_root(place).ok_or("loan wrapper owner")?;
                            let value = self.expr(place)?;
                            self.wrapper_aliases.insert(key, value);
                            self.aliases.insert(key, root);
                            continue;
                        }
                        let field_expr = match init.kind {
                            E::Struct(_, fields, hir::StructTailExpr::None) if fields.len() == 1 => {
                                Some(fields[0].expr)
                            }
                            E::Call(fun, [arg])
                                if matches!(fun.kind, E::Path(ref path)
                                    if matches!(self.check.qpath_res(path, fun.hir_id), Res::Def(hir::def::DefKind::Ctor(..), _))) =>
                            {
                                Some(arg)
                            }
                            _ => None,
                        };
                        if let Some(field_expr) = field_expr {
                        let mut cursor = field_expr;
                        while let E::Unary(hir::UnOp::Deref, next) | E::AddrOf(_, _, next) | E::DropTemps(next) | E::Use(next, _) = cursor.kind {
                            cursor = next;
                        }
                        if let E::Path(_) = cursor.kind
                            && let Ok(place) = self.expr(cursor)
                        {
                            self.wrapper_aliases.insert(key, place);
                            continue;
                        }
                        return Err("loan wrapper binding of a computed borrow".into());
                        }
                    }
                    if let Some((key, init)) = self.once_tail(local) {
                        self.once_tails.insert(key, init);
                        continue;
                    }
                    if self.prepare_exact_chunks(b, local, &mut lines)? {
                        continue;
                    }
                    // assert_eq!/assert_ne! construct a panic-only AssertKind
                    // payload. The panic call is lowered to a trap without its
                    // diagnostic payload, so this binding is dead in Blood.
                    if ty.ty_adt_def().is_some_and(|def| {
                        self.tcx.def_path_str(def.did()) == "core::panicking::AssertKind"
                    }) {
                        continue;
                    }
                    if let Some(init) = local.init
                        && let E::Closure(_) = init.kind
                        && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                        && (mode == hir::BindingMode::NONE
                            || mode == hir::BindingMode::MUT && !self.local_reassigned(b, key))
                        && self.check.expr_ty(init) == ty
                        && local.els.is_none()
                        && let Some((fn_ty, value)) = self.stored_closure_value(init)?
                    {
                        let name = self.local_name(key);
                        lines.push(format!("let {name}: {fn_ty} = {value}"));
                        self.local_fn_closures.insert(key);
                        self.bindings.insert(key, name);
                        continue;
                    }
                    if let Some(init) = local.init
                        && let E::Closure(closure) = init.kind
                        && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                        && (mode == hir::BindingMode::NONE
                            || mode == hir::BindingMode::MUT && !self.local_reassigned(b, key))
                        && self.check.expr_ty(init) == ty
                        && self
                            .tcx
                            .closure_captures(closure.def_id)
                            .iter()
                            .all(|capture| {
                                // The shared borrow keeps these places unchanged
                                // until the last call, so each call can read them.
                                matches!(
                                    capture.info.capture_kind,
                                    ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
                                ) || self.sole_callable_capture(capture)
                                    // A unique borrow lasts until the last call,
                                    // so only the calls themselves touch the place.
                                    || self.fmt_writer_closure(init)
                                        && matches!(capture.info.capture_kind, ty::UpvarCapture::ByRef(_))
                                    || self.direct_array_capture(b, key, capture)
                                    || self.fixed_copy_capture(init, capture)
                            })
                        && local.els.is_none()
                    {
                        self.local_closures.insert(key, init);
                        continue;
                    }
                    // A function item is zero-sized and copyable. Only materialize
                    // it here if the binding still has the item type. Coercions
                    // to function pointers go through the callback checks below.
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && matches!(ty.kind(), ty::FnDef(..))
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                        && let ty::FnDef(function, function_args) = *self.check.expr_ty(init).kind()
                    {
                        let fn_args = function_args.skip_binder();
                        let sig = self.tcx.instantiate_bound_regions_with_erased(
                            self.tcx
                                .fn_sig(function)
                                .instantiate(self.tcx, fn_args)
                                .skip_normalization(),
                        );
                        if sig.safety().is_unsafe()
                            || sig.inputs().len() != 1
                            || sig.inputs()[0].is_ref()
                            || sig.output().is_ref()
                            || !self.tcx.type_is_copy_modulo_regions(
                                ty::TypingEnv::post_analysis(self.tcx, self.id),
                                sig.inputs()[0],
                            )
                        {
                            return Err("unsupported function item binding".into());
                        }
                        let input = self.ty(sig.inputs()[0])?;
                        let output = self.ty(sig.output())?;
                        let value = self.function_value(init, None)?;
                        lines.push(format!(
                            "let {}: fn({input}) -> {output} = {value}",
                            self.local_name(key)
                        ));
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && (self.symbolic_rows_binding(local.pat, init, &mut lines)?
                            || self.mutable_as_chunks_binding(local.pat, init)?)
                    {
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && (self.mutable_split_at_binding(local.pat, init, &mut lines)?
                            || self.select_prefix_binding(local.pat, init, &mut lines)?)
                    {
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && self.byte_chunks(local.pat, init, &mut lines)?
                    {
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && self.tuple_chars_snapshots(local.pat, init, &mut lines)?
                    {
                        continue;
                    }
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) =
                            local.pat.kind
                        && local.els.is_none()
                        && let Some((snapshot_ty, snapshot)) = self.chars_snapshot(init)?
                    {
                        lines.push(format!(
                            "let {}: {snapshot_ty} = {snapshot}",
                            self.local_name(key)
                        ));
                        self.chars_snapshots.insert(key);
                        continue;
                    }
                    // A shared iterator borrows the slice, not the binding that
                    // holds its descriptor. Capture unstable receivers now so
                    // a later reassignment cannot redirect the iterator.
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && local.els.is_none()
                        && let E::MethodCall(_, recv, [], _) = init.kind
                        && let Some(id) = self.check.type_dependent_def_id(init.hir_id)
                        && self.inherent_slice_method(id, &["iter", "iter_mut"])
                    {
                        let symbolic = self.symbolic_array_chunks(recv, "as_chunks").map(|(base, _)| base);
                        let shared = self
                            .direct_array_chunks_parts(recv)
                            .map(|(base, _, _, _)| base)
                            .or(symbolic);
                        if shared.is_some()
                            || self.direct_mutable_array_chunks_parts(init).is_some()
                            || self.symbolic_array_chunks(recv, "as_chunks_mut").is_some()
                        {
                            if let Some(base) = shared
                                && !self.local_field_place(base)
                            {
                                let element = self
                                    .check
                                    .expr_ty(base)
                                    .peel_refs()
                                    .sequence_element_type(self.tcx);
                                let source = self.unique_local(format!(
                                    "baChunksSource{}", key.local_id.as_u32()
                                ));
                                lines.push(format!(
                                    "let {source}: [{}] = {}",
                                    self.ty(element)?,
                                    self.expr(base)?
                                ));
                                self.expr_substitutions.insert(base.hir_id, source);
                            }
                            self.lazy_iterators.insert(key, init);
                            continue;
                        }
                    }
                    // An immediately consumed exact cursor can use the same
                    // checked window as a direct for-loop source. No statement
                    // may run between evaluating the width and entering the loop.
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                        && self.direct_mutable_exact_chunks_parts(init).is_some()
                        && match b.stmts.get(statement_index + 1).map(|next| next.kind) {
                            Some(StmtKind::Semi(next) | StmtKind::Expr(next)) => Some(next),
                            Some(_) => None,
                            None => b.expr,
                        }
                        .is_some_and(|mut next| {
                            while let E::DropTemps(inner) | E::Use(inner, _) = next.kind {
                                next = inner;
                            }
                            matches!(next.kind, E::Match(head, _, MatchSource::ForLoopDesugar)
                                if matches!(head.kind, E::Call(_, [source]) if self.expr_local(source) == Some(key)))
                        })
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    // A borrowed byte scan with a literal seed and no
                    // captures has no construction effects to move. The
                    // loop consumes its binding once, even across lets.
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && local.els.is_none()
                        && self.lazy_io_scan(init)
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    // A reverse or forward zip chain over plain slice
                    // iteration has no runtime representation of its own.
                    // When the very next statement consumes the cursor, defer
                    // the chain to that loop; the construction is effect-free,
                    // so the deferral moves no effect. Unlike the adapter
                    // registration below, the cursor binding may be mutable:
                    // Rust needs `mut` for next() while the dissolution never
                    // observes the binding itself.
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::MUT,
                            key,
                            _,
                            None,
                        ) = local.pat.kind
                        && self.rev_zip_chain_tree(init).is_some()
                        && match b.stmts.get(statement_index + 1).map(|next| next.kind) {
                            Some(StmtKind::Let(next)) => next.init,
                            Some(StmtKind::Semi(next) | StmtKind::Expr(next)) => Some(next),
                            Some(StmtKind::Item(_)) => None,
                            None => b.expr,
                        }
                        .is_some_and(|next| self.evaluates_first(next, key))
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && local.els.is_none()
                        && let E::MethodCall(_, _, _, _) = init.kind
                        && self
                            .check
                            .type_dependent_def_id(init.hir_id)
                            .is_some_and(|id| {
                                let name = self.tcx.item_name(id);
                                let adapter = self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                                    self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                                }) && matches!(
                                    name.as_str(),
                                    "map"
                                        | "flat_map"
                                        | "filter"
                                        | "copied"
                                        | "cloned"
                                        | "enumerate"
                                        | "zip"
                                        | "rev"
                                        | "scan"
                                        | "skip"
                                        | "take"
                                        | "step_by"
                                        | "chain"
                                        | "filter_map"
                                        | "flatten"
                                );
                                // A local str or String has no evaluation effects.
                                // Construct its Chars at the immediately following use.
                                let text = self.direct_chars_receiver(init)
                                    .is_some_and(|recv| self.expr_local(recv).is_some());
                                adapter || text || self.parallel_slice_owner(init).is_some()
                                    || self.rayon_method(init, "par_chunks_mut", "ParallelSliceMut")
                            })
                        && match b.stmts.get(statement_index + 1).map(|next| next.kind) {
                            Some(StmtKind::Let(next)) => next.init,
                            Some(StmtKind::Semi(next) | StmtKind::Expr(next)) => Some(next),
                            Some(StmtKind::Item(_)) => None,
                            None => b.expr,
                        }
                        .is_some_and(|next| self.evaluates_first(next, key))
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    if wide_int(ty)
                        && let Some(init) = local.init
                        && let PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::MUT,
                            key,
                            _,
                            None,
                        ) = local.pat.kind
                        && local.els.is_none()
                        && self.check.expr_ty(init) == ty
                    {
                        let value = self.wide_value(init)?;
                        lines.push(format!(
                            "let {}: (u64, u64) = {value}",
                            self.local_name(key)
                        ));
                        continue;
                    }
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && matches!(local.pat.kind, PatKind::Tuple(..))
                    {
                        if self.split_binding(local.pat, init, &mut lines)? {
                            continue;
                        }
                        if self.tuple_of_borrows(local.pat, init, &mut lines)? {
                            continue;
                        }
                        let init_ty = self.check.expr_ty(init);
                        let tuple_ty = match init_ty.kind() {
                            ty::Tuple(_) => Some(init_ty),
                            ty::Ref(_, inner, hir::Mutability::Mut)
                                if matches!(inner.kind(), ty::Tuple(..)) =>
                            {
                                Some(*inner)
                            }
                            ty::Ref(_, inner, hir::Mutability::Not)
                                if matches!(inner.kind(), ty::Tuple(..))
                                    && !self.plain_copy_data(*inner)
                                    && let E::AddrOf(hir::BorrowKind::Ref, _, place) = init.kind
                                    && self.builtin_projection(place) =>
                            {
                                Some(*inner)
                            }
                            _ => None,
                        };
                        let mut setup = Vec::new();
                        if let Some(tuple_ty) = tuple_ty
                            && let Some(place) = self.exclusive_place(init, &mut setup)?
                            && let Some(bindings) =
                                self.tuple_reference_binding_map(local.pat, &place, tuple_ty)
                        {
                            lines.extend(setup);
                            for (key, access) in bindings {
                                self.bindings.insert(key, access);
                                if let Some(root) = self.place_root(init) {
                                    self.aliases.insert(key, root);
                                }
                            }
                            continue;
                        }
                    }
                    // Destructuring disjoint mutable tuple fields creates
                    // independent aliases to those fields. Keeping each alias
                    // as the field place is exact; there is no temporary copy
                    // whose destruction or panic path could skip a writeback.
                    // Match ergonomics reaches the same shape without an
                    // explicit outer `&mut` pattern when the fields use
                    // `ref mut` directly.
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let Some((fields, _)) = match local.pat.kind {
                            PatKind::Ref(inner, ..) => match inner.kind {
                                PatKind::Tuple(fields, rest) if rest.as_opt_usize().is_none() => {
                                    Some((fields, false))
                                }
                                _ => None,
                            },
                            PatKind::Tuple(fields, rest) if rest.as_opt_usize().is_none() => {
                                Some((fields, true))
                            }
                            _ => None,
                        }
                        && fields.iter().all(|field| match field.kind {
                            PatKind::Binding(mode, key, _, None) => {
                                matches!(mode, hir::BindingMode::REF | hir::BindingMode::REF_MUT)
                                    || matches!(
                                        self.check.instantiate(self.check.node_type(key)).kind(),
                                        ty::Ref(..)
                                    )
                            }
                            _ => false,
                        })
                        && (matches!(self.check.expr_ty(init).kind(), ty::Tuple(..))
                            || matches!(
                                self.check.expr_ty(init).kind(),
                                ty::Ref(_, inner, hir::Mutability::Mut)
                                    if matches!(inner.kind(), ty::Tuple(..))
                            ))
                        && (matches!(self.check.expr_ty(init).kind(), ty::Ref(..))
                            || fields.iter().any(|field| match field.kind {
                                PatKind::Binding(mode, ..) => {
                                    matches!(
                                        mode,
                                        hir::BindingMode::REF | hir::BindingMode::REF_MUT
                                    )
                                }
                                _ => false,
                            }))
                    {
                        let Some(place) = self.exclusive_place(init, &mut lines)? else {
                            return Err("mutable tuple pattern place".into());
                        };
                        let unary = fields.len() == 1;
                        for (index, field) in fields.iter().enumerate() {
                            let PatKind::Binding(_, key, _, None) = field.kind else {
                                unreachable!()
                            };
                            let access = if unary && index == 0 {
                                format!("{place}.field0")
                            } else {
                                format!("{place}.{index}")
                            };
                            self.bindings.insert(key, access);
                            if let Some(root) = self.place_root(init) {
                                self.aliases.insert(key, root);
                            }
                        }
                        continue;
                    }
                    // Match ergonomics can borrow disjoint struct fields at
                    // once. Keep each binding as its field place, as for the
                    // tuple pattern above; moving or copying the aggregate
                    // would detach later writes.
                    if local.els.is_none()
                        && let Some(init) = local.init
                        && let PatKind::Struct(_, fields, _) = local.pat.kind
                        && fields.iter().all(|field| match field.pat.kind {
                            PatKind::Wild => true,
                            PatKind::Binding(mode, key, _, None) => {
                                !self.local_reassigned(b, key)
                                    && (mode == hir::BindingMode::REF_MUT
                                        || matches!(
                                            self.check
                                                .instantiate(self.check.node_type(key))
                                                .kind(),
                                            ty::Ref(_, _, hir::Mutability::Mut)
                                        ))
                            }
                            _ => false,
                        })
                        && matches!(
                            self.check.expr_ty(init).kind(),
                            ty::Ref(_, inner, hir::Mutability::Mut)
                                if inner.ty_adt_def().is_some_and(|def| def.is_struct())
                        )
                    {
                        let Some(place) = self.exclusive_place(init, &mut lines)? else {
                            return Err("mutable struct pattern place".into());
                        };
                        for field in fields {
                            let PatKind::Binding(_, key, _, None) = field.pat.kind else {
                                continue;
                            };
                            self.bindings
                                .insert(key, format!("{place}.{}", ident(field.ident)));
                            if let Some(root) = self.place_root(init) {
                                self.aliases.insert(key, root);
                            }
                        }
                        continue;
                    }
                    if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                        // The borrow is exclusive while the name is in use, so
                        // the name can stand for the place itself.
                        if let Some(init) = local.init
                            && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                            && !self.program.functions[&self.key].field_slice.as_ref()
                                .is_some_and(|view| view.fallible() && view.borrow == init.hir_id)
                            && match mode {
                                hir::BindingMode::REF_MUT => {
                                    !self.check.expr_ty(init).is_ref()
                                        && self.local_field_place(init)
                                        && !self.box_write_place(init)
                                }
                                hir::BindingMode::NONE => self.check.expr_ty(init) == ty,
                                hir::BindingMode::MUT => {
                                    self.check.expr_ty(init) == ty && !self.local_reassigned(b, key)
                                }
                                _ => false,
                            }
                            && let Some(place) = self.exclusive_place(init, &mut lines)?
                        {
                            if let Some(root) = self.place_root(init) {
                                self.aliases.insert(key, root);
                            }
                            self.transparent_reference_places.insert(key);
                            self.bindings.insert(key, place);
                            continue;
                        }
                        if let Some(init) = local.init
                            && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) =
                                local.pat.kind
                            && self.check.expr_ty(init) == ty
                            && matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                            && self.mutable_chunk_cursor_reassignments(b, key)
                        {
                            let (base, length, offset) = self.mutable_array_chunk_owner(init)?
                                .ok_or("mutable slice cursor place")?;
                            if let Some(root) = self.place_root(init) {
                                self.aliases.insert(key, root);
                            }
                            let cursor = local.hir_id.local_id.as_u32();
                            let start = self.unique_local(format!("baCursorStart{cursor}"));
                            let end = self.unique_local(format!("baCursorEnd{cursor}"));
                            let initial = offset.as_deref().unwrap_or("0u64");
                            lines.push(format!("let {start}: u64 = {initial}"));
                            lines.push(format!("let {end}: u64 = {start} + {length}"));
                            self.mutable_range_aliases.insert(
                                key,
                                MutableRangeAlias {
                                    base: base.clone(),
                                    start: start.clone(),
                                    end: end.clone(),
                                },
                            );
                            self.bindings.insert(key, format!("{base}[{start}..{end}]"));
                            continue;
                        }
                        if let Some(init) = local.init
                            && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                            && (mode == hir::BindingMode::NONE
                                || mode == hir::BindingMode::MUT && !self.local_reassigned(b, key))
                            && self.check.expr_ty(init) == ty
                        {
                            if mode == hir::BindingMode::NONE
                                && (self.try_slice_alias(init, key, &mut lines)?
                                    || self.indexed_loan_alias(init, key, &mut lines)?
                                    || self.copy_out_loan_alias(init, key, &mut lines)?)
                            {
                                continue;
                            }
                            // A direct borrow extends a fresh struct's lifetime to
                            // the enclosing block. Give it one storage location,
                            // even when constructing it has side effects.
                            if mode == hir::BindingMode::NONE
                                && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, value) =
                                    init.kind
                                && matches!(value.kind, E::Call(..) | E::Struct(..))
                                && let inner = self.check.expr_ty(value)
                                && inner.ty_adt_def().is_some_and(|def| def.is_struct())
                                && !inner.has_non_region_param()
                                && !inner.needs_drop(
                                    self.tcx,
                                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                                )
                                && crate::types::loan_wrapper_inner(self.tcx, inner).is_none()
                            {
                                let name = self.local_name(key);
                                let local_ty = self.program.types.signature_type(inner)?;
                                let value = self.direct_value(value)?;
                                lines.push(format!("let {name}: {local_ty} = {value}"));
                                continue;
                            }
                            let mut range_lines = Vec::new();
                            let range = match self.subslice_dest(init, &mut range_lines)? {
                                Some(range) => Some(range),
                                None => self.projected_slice_alias(
                                    b, statement_index, key, init, &mut range_lines,
                                )?,
                            };
                            if let Some((base, start, end)) = range {
                                lines.extend(range_lines);
                                if let Some(root) = self.place_root(init) {
                                    self.aliases.insert(key, root);
                                }
                                self.mutable_range_aliases.insert(
                                    key,
                                    MutableRangeAlias {
                                        base: base.clone(),
                                        start: start.clone(),
                                        end: end.clone(),
                                    },
                                );
                                self.bindings.insert(key, format!("{base}[{start}..{end}]"));
                                continue;
                            }
                        }
                        // Slice `as_mut` is an identity after autoderef. When the
                        // overloaded dereference is a MIR-proven borrow of one whole
                        // Vec field, keep the local as that storage place instead of
                        // materializing an unrepresentable mutable slice reference.
                        if let Some(init) = local.init
                            && local.els.is_none()
                            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind
                            && let E::MethodCall(_, receiver, [], _) = init.kind
                            && let Some(method) = self.check.type_dependent_def_id(init.hir_id)
                            && self.tcx.trait_of_assoc(method).is_some_and(|tr| {
                                self.tcx.is_diagnostic_item(sym::AsMut, tr)
                            })
                            && matches!(self.check.expr_ty(init).kind(),
                                ty::Ref(_, out, hir::Mutability::Mut) if out.is_slice())
                            && matches!(self.check.expr_ty_adjusted(receiver).kind(),
                                ty::Ref(_, adjusted, hir::Mutability::Mut) if adjusted.is_slice())
                            && self.check.expr_ty(init).peel_refs()
                                == self.check.expr_ty_adjusted(receiver).peel_refs()
                            && self.check.expr_adjustments(receiver).iter().any(|adjustment| {
                                matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                            })
                            && let Some(field) = self.deref_vec_field(
                                self.check.expr_ty(receiver).peel_refs(),
                                true,
                            )
                            && let E::Path(ref path) = receiver.kind
                            && let Ok(base) = self.path(receiver, path)
                        {
                            self.bindings.insert(key, format!("{base}.{field}"));
                            if let Some(root) = self.place_root(receiver) {
                                self.aliases.insert(key, root);
                            }
                            continue;
                        }
                        if let Some(init) = local.init
                            && local.els.is_none()
                            && let PatKind::Binding(
                                hir::BindingMode::NONE | hir::BindingMode::MUT,
                                key,
                                _,
                                None,
                            ) = local.pat.kind
                            && let ty::Ref(_, array, hir::Mutability::Mut) = ty.kind()
                            && matches!(array.kind(), ty::Array(..))
                            && let Some((place, whole_vec)) = self.mutable_array_try_into_view(init)?
                            && whole_vec
                            && self.fixed_array_view_uses_exact(b, key)
                        {
                            let ty::Array(element, _) = array.kind() else {
                                return Err("mutable array conversion type".into());
                            };
                            lines.push(format!(
                                "let {}: [{}] = {place}",
                                self.local_name(key),
                                self.ty(*element)?
                            ));
                            continue;
                        }
                        if crate::types::mutable_view(self.tcx, ty)
                            && let Some(init) = local.init
                            && let PatKind::Binding(
                                hir::BindingMode::NONE | hir::BindingMode::MUT,
                                key,
                                _,
                                None,
                            ) = local.pat.kind
                            && local.els.is_none()
                        {
                            // Blood copies a range of array storage into an immutable view.
                            let mut source = init;
                            while let E::AddrOf(_, _, inner)
                            | E::DropTemps(inner)
                            | E::Use(inner, _) = source.kind
                            {
                                source = inner;
                            }
                            if let E::Index(base, ..) = source.kind
                                && self.check.expr_ty(base).peel_refs().is_array()
                            {
                                return Err("mutable array view".into());
                            }
                            if let Some(projected) = self.projected_slice_scope(
                                b,
                                statement_index,
                                key,
                                init,
                                lines.len(),
                            )? {
                                if scope.replace(projected).is_some() {
                                    return Err("overlapping projected slices".into());
                                }
                                continue;
                            }
                            let local_ty = self.program.types.mutable_view_type(ty)?;
                            let value = self.expr(init)?;
                            lines.push(format!(
                                "let {}: {local_ty} = {value}",
                                self.local_name(key)
                            ));
                            continue;
                        }
                        if self.tree_cursor(b, local, &mut lines)? {
                            continue;
                        }
                        if self.map_cursor(b, local, &mut lines)? {
                            continue;
                        }
                        if let Some((key, _)) = self.program.functions[&self.key].result_loan
                            && local.pat.hir_id == key
                            && let Some(init) = local.init
                            && let Some(root) = self.place_root(init)
                        {
                            let place = self.expr(init)?;
                            self.bindings.insert(key, place);
                            self.aliases.insert(key, root);
                            continue;
                        }
                        if self.projected_update(b, statement_index, &mut lines)? {
                            continue;
                        }
                        return Err("local mutable reference alias".into());
                    }
                    if crate::types::nested_shared_str(ty)
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) =
                            local.pat.kind
                        && let Some(init) = local.init
                        && local.els.is_none()
                    {
                        let text = if self.contains_text_view(init) {
                            self.owned_text_expr(init)?
                        } else {
                            format!("({}).clone()", self.expr(init)?)
                        };
                        lines.push(format!("let {}: str = {text}", self.local_name(key)));
                        continue;
                    }
                    if ty.is_ref()
                        && let PatKind::Binding(mode, key, _, subpattern) = local.pat.kind
                        && !crate::types::nested_shared_str(ty)
                        && !crate::types::shared_slice(ty)
                        && (mode == hir::BindingMode::MUT
                            || mode == hir::BindingMode::NONE
                                && local.init.is_some_and(|init| self.reads_rebindable_ref(init)))
                    {
                        // Rebinding a shared scalar changes which value we read,
                        // never the lender. A copy of the reference must also
                        // retain its old value across subsequent rebindings.
                        let (ty::Ref(_, inner, hir::Mutability::Not), None, Some(init)) =
                            (*ty.kind(), subpattern, local.init)
                        else {
                            return Err("reassignable reference".into());
                        };
                        if mode == hir::BindingMode::MUT
                            && self.shared_map_cursor(b, key, init, inner, &mut lines)?
                        {
                            continue;
                        }
                        if self.tree_cursors.contains(&key) {
                            self.start_tree_cursor(key, inner, init, &mut lines)?;
                            continue;
                        }
                        if matches!(inner.kind(), ty::Param(_)) {
                            // Concrete callers must supply a scalar Freeze witness.
                            let freeze = self.tcx.lang_items().freeze_trait().ok_or("Freeze trait")?;
                            self.propagated_refs
                                .borrow_mut()
                                .push(ty::TraitRef::new(self.tcx, freeze, [inner]));
                        } else if scalar_default(inner).is_none() || wide_int(inner) {
                            return Err("reassignable reference".into());
                        }
                        let value = self.expr(init)?;
                        lines.push(format!(
                            "let {}: {} = {value}", self.local_name(key), self.ty(inner)?
                        ));
                        continue;
                    }
                    if local.init.is_none()
                        && let PatKind::Tuple(parts, _) = local.pat.kind
                    {
                        // rustc proves definite initialization independently for
                        // each binding. No tuple value exists before assignment.
                        for part in parts {
                            let PatKind::Binding(
                                hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None,
                            ) = part.kind else {
                                return Err("uninitialized tuple pattern".into());
                            };
                            let ty = self.check.pat_ty(part);
                            let default = scalar_default(ty).ok_or("uninitialized tuple element")?;
                            lines.push(format!(
                                "let {}: {} = {default}",
                                self.local_name(key),
                                self.ty(ty)?
                            ));
                        }
                        continue;
                    }
                    // A shared borrow of a non-snapshot element needs the
                    // original storage. Capture the index once, including the
                    // bounds check, before lowering any uses of the binding.
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) =
                            init.kind
                        && let E::Index(base, index, _) = place.kind
                        && self.check.expr_ty(init) == ty
                        && !self.check.expr_ty(place).is_ref()
                        && self.builtin_index(base, index)
                        && self.local_field_place(base)
                        && self.mutable_range_alias(base).is_none()
                        && self.array_chunks_local(base).is_none()
                        && !self.program.types.snapshot_ref(ty)
                        && let Some(root) = self.place_root(base)
                        && let Some(access) = self.exclusive_place(place, &mut lines)?
                    {
                        self.aliases.insert(key, root);
                        self.bindings.insert(key, access);
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && let Some(view) = self.stored_join_view(b, key, init)
                    {
                        let local_ty = self.program.types.signature_type(ty)?;
                        lines.push(format!(
                            "let {}: {local_ty} = {}",
                            self.local_name(key),
                            view?
                        ));
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && let Some((source, len)) = self.raw_parts_byte_source(init)
                        && self.single_local_use(b, key)
                    {
                        let bound = self.unique_local(format!(
                            "baRawSliceLen{}",
                            init.hir_id.local_id.as_u32()
                        ));
                        let len = self.expr(len)?;
                        lines.push(format!("let {bound}: u64 = {len}"));
                        self.raw_byte_slices
                            .insert(key, RawByteSlice { source, len: bound });
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && let Some(source) = self.byte_buffer_cast_source(init)
                        && self.single_local_use(b, key)
                    {
                        // Constructing the raw pointer has no effect in Rust.
                        // Keep only its typed layout provenance for the unique
                        // mutable reborrow that may consume it later.
                        self.byte_buffer_casts.insert(key, source);
                        continue;
                    }
                    let value = if let Some(init) = local.init {
                        if local.els.is_some()
                            && let Some(converted) =
                                self.integer_try_from_unobserved(init, local.pat)?
                        {
                            converted
                        } else {
                            self.text_copy_value(init)?
                        }
                    } else {
                        if !matches!(local.pat.kind, PatKind::Binding(_, _, _, None)) {
                            return Err("uninitialized local".into());
                        }
                        match scalar_default(ty) {
                            Some(value) => value.into(),
                            // An empty string has no allocation or user
                            // destructor. rustc proves the assignment
                            // dominates every use of the actual value.
                            None if ty.ty_adt_def().is_some_and(|def| {
                                self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                            }) => "\"\"".into(),
                            // An empty byte vector has the same initialization
                            // property, for the standard allocator only.
                            None if self.program.types.vec_element(ty) == Some(self.tcx.types.u8)
                                && matches!(ty.kind(), ty::Adt(_, args)
                                    if self.program.types.global_allocator(args)) => "[]".into(),
                            None => match self.copy_adt_placeholder(ty) {
                                Ok(value) => value,
                                Err(error) => match self.plain_default(ty) {
                                    // rustc definite-initialization analysis
                                    // guarantees every read of this local is
                                    // dominated by an assignment, so the
                                    // placeholder is never observed.
                                    Some(value) => value,
                                    None => return Err(error),
                                },
                            },
                        }
                    };
                    // Reuse the original place for shared aliases, especially
                    // Cell and structs containing Cell. Copying loses writes.
                    if let Some(init) = local.init
                        && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                        && (mode == hir::BindingMode::REF
                            || (matches!(mode, hir::BindingMode::NONE | hir::BindingMode::MUT)
                                && ty.is_ref()))
                        && local.els.is_none()
                    {
                        // A shared slice is already a Blood view, so keep its
                        // lender relationship instead of flattening it to a copy.
                        if crate::types::shared_slice(ty) {
                            let local_ty = self.program.types.signature_type(ty)?;
                            lines.push(format!(
                                "let {}: {local_ty} = {value}",
                                self.local_name(key)
                            ));
                            continue;
                        }
                        // A shared str cannot observe writes. Materialize the
                        // text once, even if the initializer calls a getter.
                        if crate::types::shared_str(ty) {
                            let text = if self.contains_text_view(init) {
                                self.owned_text_expr(init)?
                            } else {
                                format!("({value}).clone()")
                            };
                            lines.push(format!("let {}: str = {text}", self.local_name(key)));
                            continue;
                        }
                        let place = match init.kind {
                            E::AddrOf(_, _, x) => x,
                            _ => init,
                        };
                        if self
                            .program
                            .types
                            .optional_projection(self.check.raw, init)
                            .is_some()
                        {
                            lines.push(format!("let {} = {value}", self.local_name(key)));
                            continue;
                        }
                        let place = self
                            .program
                            .types
                            .rc_projection(self.check.raw, place)
                            .unwrap_or(place);
                        if !matches!(place.kind, E::Path(_)) {
                            let shared = matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not));
                            let mut checks = Vec::new();
                            if !shared || !self.stable_place(place, &mut checks)? {
                                // The data cannot change while it is borrowed,
                                // so a copy reads the same values.
                                if shared && self.program.types.snapshot_ref(ty) {
                                    lines.push(format!(
                                        "let {}: {} = ({value}).clone()",
                                        self.local_name(key),
                                        self.ty(ty)?
                                    ));
                                    continue;
                                }
                                // An explicit borrow pins this field until the
                                // last use, even on a mutable owner. Copying a
                                // reference out of a field does not pin it.
                                if !shared
                                    || !matches!(
                                        init.kind,
                                        E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _)
                                    )
                                    || !matches!(place.kind, E::Field(..))
                                    || !self.local_field_place(place)
                                {
                                    return Err("borrowed place alias".into());
                                }
                            }
                            lines.extend(checks);
                        }
                        let actual = self.check.expr_ty(init);
                        if let Some(tr) = dynamic(self.check.expr_ty_adjusted(init))
                            && dynamic(actual).is_none()
                        {
                            // The enum owns its payload. Only snapshot a shared
                            // borrow when a copy cannot detach writes to it.
                            let receiver = Self::trait_receiver(actual)?;
                            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                            if !self.tcx.type_is_copy_modulo_regions(env, receiver) {
                                return Err("non-Copy local trait object coercion".into());
                            }
                            let object = self.trait_object(tr, receiver, &value)?;
                            lines.push(format!("let {} = {object}", self.local_name(key)));
                            continue;
                        }
                        if let Some(root) = self.place_root(init) {
                            self.aliases.insert(key, root);
                        }
                        self.bindings.insert(key, value);
                        continue;
                    }
                    if local.els.is_none()
                        && matches!(local.pat.kind, PatKind::Struct(..) | PatKind::Slice(..))
                    {
                        let base = self
                            .unique_local(format!("baParts{}", local.pat.hir_id.local_id.as_u32()));
                        let source_ty = local
                            .init
                            .map(|init| self.check.expr_ty(init))
                            .unwrap_or(ty);
                        let mut ultimate = source_ty;
                        while let ty::Ref(_, inner, hir::Mutability::Not) = ultimate.kind() {
                            ultimate = *inner;
                        }
                        let base_value = if source_ty.is_ref()
                            && !self.program.types.is_copy(ultimate)
                            && self.program.types.snapshot_borrowed_data(source_ty)
                        {
                            format!("({value}).clone()")
                        } else {
                            value.clone()
                        };
                        lines.push(format!("let {base}: {} = {base_value}", self.ty(ty)?));
                        self.bind_parts(local.pat, &base, &mut lines)?;
                        continue;
                    }
                    let pat = match local.pat.kind {
                        PatKind::Tuple(..) if local.els.is_none() => {
                            let snapshot = local.init.is_some_and(|init| self.matched_snapshot(init));
                            self.tuple_binding(local.pat, snapshot)?
                        }
                        PatKind::Binding(hir::BindingMode::MUT, key, _, None) => {
                            self.local_name(key)
                        }
                        _ => self.pattern(local.pat)?,
                    };
                    if !self.take_pattern_guards().is_empty() {
                        return Err("local constant pattern".into());
                    }
                    let mut line = if let Some(else_block) = local.els {
                        format!("let {pat} = {value} else {}", self.statements(else_block)?)
                    } else {
                        // Preserve a returned slice holder as a live view. A
                        // snapshot type would detach writes from the lender.
                        let local_ty = if let Some(init) = local.init
                            && let E::MethodCall(..) = init.kind
                            && let Some(target) = self.check.type_dependent_def_id(init.hir_id)
                            && let Some(function) = self.program.functions.get(&Key::original(target))
                            && let Some(view) = &function.field_slice
                            && view.returns_holder()
                            && let Ok(key) = self.call_key(target, self.check.node_args(init.hir_id))
                            && self.program.functions.get(&key).is_some_and(|f| f.field_slice.is_some())
                        {
                            view.output_type(&self.program.types, ty)?
                        } else if let Some(font) = self.scaled_font_binding(local, ty) {
                            font?
                        } else if let Some(storage) = self.program.functions[&self.key].link_view
                            .as_ref().and_then(|view| view.storage(ty))
                        {
                            storage.into()
                        } else if self.program.types.is_partial_view(ty) && !self.complete_query(ty) {
                            self.program.types.partial_view_type(ty)?
                        } else {
                            self.program.types.signature_type(ty)?
                        };
                        if local.init.is_some_and(|init| self.branch_take_unwrap_shape(init)) {
                            if let PatKind::Binding(_, key, _, None) = local.pat.kind {
                                self.erased_boxes.insert(key);
                            }
                            format!("let {pat} = {value}")
                        } else if let PatKind::Tuple(parts, dots) = local.pat.kind
                            && dots.as_opt_usize().is_none()
                            && let ty::Tuple(fields) = ty.kind()
                            && fields.iter().all(|field| field.is_primitive() && !wide_int(field))
                            && parts.iter().all(|part| {
                                matches!(part.kind,
                                    PatKind::Wild | PatKind::Binding(hir::BindingMode::NONE, _, _, None))
                            })
                            && local.init.is_some_and(|init| {
                                matches!(init.kind, E::Call(fun, _) if self.expr_local(fun).is_some())
                            })
                        {
                            // Destructuring a callback result keeps a read
                            // borrow alive over later slice view writes.
                            let whole = self.unique_local(format!("baTuple{}", stmt.hir_id.local_id.as_u32()));
                            lines.push(format!("let {whole}: {local_ty} = {value}"));
                            for (index, part) in parts.iter().enumerate() {
                                if let PatKind::Binding(_, key, _, None) = part.kind {
                                    let name = self.local_name(key);
                                    let field = self.ty(fields[index])?;
                                    lines.push(format!("let {name}: {field} = {whole}.{index}"));
                                }
                            }
                            continue;
                        } else {
                            format!("let {pat}: {local_ty} = {value}")
                        }
                    };
                    if pat == "_" {
                        line = format!("let ignored{} = {value}", stmt.hir_id.local_id.as_u32());
                    }
                    lines.push(line);
                    if let Some(restore) = self.object_owner_restore(local, ty)? {
                        lines.push(restore);
                    }
                    if local.els.is_none()
                        && local.init.is_some()
                        && let PatKind::Binding(_, key, ident, None) = local.pat.kind
                        && matches!(ty.kind(), ty::Adt(def, _) if def.did().is_local() && def.has_dtor(self.tcx))
                    {
                        if self.local_reassigned(b, key) {
                            return Err("reassigned observable drop local".into());
                        }
                        let place = self.local_name(key);
                        if let Some(defer) = self.custom_drop_defer(ty, &place)? {
                            lines.push(format!("defer {defer}"));
                            self.register_drop_defer(key, ident);
                        }
                    }
                }
                StmtKind::Expr(x) | StmtKind::Semi(x) => {
                    if let Some(code) = self.directed_operation(x)? {
                        lines.push(code);
                        continue;
                    }
                    if let Some(order) = self.slice_order_statement(x)? {
                        lines.push(order);
                        continue;
                    }
                    if let Some(update) = self.discarded_hash_update(x)? {
                        lines.push(update);
                        continue;
                    }
                    if let Some(entry) = self.discarded_entry_insert(x)? {
                        lines.push(entry);
                        continue;
                    }
                    if let Some(write) = self.discarded_byte_write(x)? {
                        lines.push(write);
                        continue;
                    }
                    // A discarded loan needs no writeback: the callee has
                    // already changed the owner in place.
                    let callee = match x.kind {
                        E::MethodCall(..) => self.check.type_dependent_def_id(x.hir_id),
                        E::Call(fun, _) => match self.check.expr_ty(fun).kind() {
                            ty::FnDef(id, _) => Some(*id),
                            _ => None,
                        },
                        _ => None,
                    };
                    if callee.is_some_and(|id| {
                        self.program
                            .functions
                            .get(&Key::original(id))
                            .is_some_and(|function| function.loan_projection.is_some())
                    }) {
                        self.loan_claimed = true;
                    }
                    let ty = self.check.expr_ty(x);
                    if result_parts(self.tcx, ty).is_some() {
                        return Err("discarded Result".into());
                    }
                    // A macro-selected architecture branch is often
                    // `if true { return arch(...) }`. After constant-folding
                    // the condition, the rest of the function is unreachable
                    // in Rust and must not impose unsupported fallback code.
                    let terminates = matches!(x.kind, E::If(cond, yes, _)
                        if literal_condition(cond) == Some(true) && definite_divergence(yes));
                    let value = self.expr(x)?;
                    if !ty.is_unit() && !ty.is_never() {
                        lines.push(format!(
                            "let ignored{} = {value}",
                            stmt.hir_id.local_id.as_u32()
                        ));
                    } else {
                        lines.push(value);
                    }
                    if terminates {
                        self.terminated_blocks.insert(b.hir_id);
                        break;
                    }
                }
                StmtKind::Item(_) => (),
            }
        }
        if let Some(s) = scope {
            s.finish(&mut lines);
        }
        if let Some((_, restore)) = branch_writeback {
            lines.push(restore);
        }
        Ok(lines)
    }

    fn statements(&mut self, b: &'tcx hir::Block<'tcx>) -> Code {
        if let Some(code) = self.slot_search(b) { return code; }
        if let Some(code) = self.bounded_heap(b) { return code; }

        if let Some(code) = self.packed_zip(b)? { return Ok(code); }
        if let Some(code) = self.locked_rows(b)? { return Ok(code); }
        if let Some(code) = self.locked_table(b)? { return Ok(code); }
        if let Some(code) = self.nested_option_tail(b)? {
            return Ok(code);
        }
        if let Some(code) = self.deferred_block(b)? {
            return Ok(code);
        }
        let mut lines = self.statement_lines(b)?;
        if let Some(tail) = b.expr
            && !self.terminated_blocks.contains(&b.hir_id)
        {
            if let E::Block(root, _) = self
                .tcx
                .hir_body_owned_by(self.id.expect_local())
                .value
                .kind
                && root.hir_id == b.hir_id
            {
                lines.push(self.return_value(tail)?);
            } else {
                lines.push(self.direct_value(tail)?);
            }
        }
        // A named as_chunks_mut projection also supports indexed writes
        // without a consuming loop. Its stable owner and nonzero width were
        // checked at the binding, so the projection has no deferred effects.
        if self.lazy_iterators.keys().any(|key| !self.mutable_array_views.contains_key(key)) {
            return Err("unused lazy iterator".into());
        }
        Ok(block(&lines))
    }

    fn mutable_loan_whole_return(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(loan) = self.program.functions[&self.key].loan_projection.clone() else {
            return Ok(None);
        };
        if !matches!(loan.kind, crate::program::LoanProjectionKind::Whole(_)) {
            return Ok(None);
        }
        let mut cursor = expr;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let source = if let E::MethodCall(..) = cursor.kind {
            let (callee, receiver) = self.loan_source(cursor).ok_or("mutable loan callee")?;
            if !matches!(callee.kind, crate::program::LoanProjectionKind::Whole(_))
                || callee.payload != loan.payload
            {
                return Err("mutable loan forward source".into());
            }
            receiver
        } else {
            cursor
        };
        let E::Path(ref path) = source.kind else {
            return Err("mutable loan whole source".into());
        };
        let Res::Local(local) = self.check.qpath_res(path, source.hir_id) else {
            return Err("mutable loan whole source".into());
        };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let Some(param) = body.params.get(loan.input) else {
            return Err("mutable loan whole source".into());
        };
        let PatKind::Binding(_, root, _, None) = param.pat.kind else {
            return Err("mutable loan whole source".into());
        };
        if local != root {
            return Err("mutable loan whole source".into());
        }
        if source.hir_id != cursor.hir_id {
            // The call updates the same place and already returns its copy.
            self.loan_claimed = true;
            let result = self.expr(cursor)?;
            if std::mem::take(&mut self.loan_claimed) {
                return Err("unclaimed forwarded loan".into());
            }
            return Ok(Some(result));
        }
        let owner = self
            .bindings
            .get(&local)
            .cloned()
            .unwrap_or_else(|| self.local_name(local));
        Ok(Some(format!("[({owner}).clone()]")))
    }

    pub fn mutable_loan_body(&mut self) -> Code {
        let function = &self.program.functions[&self.key];
        let loan = function
            .loan_projection
            .as_ref()
            .ok_or("mutable loan projection")?;
        let owner = function.params[loan.input].0.clone();
        match &loan.kind {
            crate::program::LoanProjectionKind::Whole(_)
            | crate::program::LoanProjectionKind::Indexed(_)
            | crate::program::LoanProjectionKind::MapValue(_) => Err("expected copy-out loan".into()),
            crate::program::LoanProjectionKind::Field(fields) => {
                let mut place = owner;
                for field in fields {
                    place.push('.');
                    place.push_str(field);
                }
                Ok(block(&[format!("[({place}).clone()]")]))
            }
            crate::program::LoanProjectionKind::EnumVariant(variant) => {
                let payload_ty = self.ty(loan.payload)?;
                let option = format!("Option<Vec<{payload_ty}>>");
                Ok(block(&[format!(
                    "match {owner} {{ .{variant} {{ field0: baLoanPayload }} => {option}.Some([(baLoanPayload).clone()]), _ => {option}.None }}"
                )]))
            }
            crate::program::LoanProjectionKind::EnumVariantIndexed(variant, index_id, _) => {
                let payload_ty = self.ty(loan.payload)?;
                let index_expr = match self.tcx.hir_node(*index_id) {
                    hir::Node::Expr(expr) => expr,
                    _ => return Err("loan index expression".into()),
                };
                let index = self.expr(index_expr)?;
                let idx_local = self.unique_local(format!("baLoanIdx{}", index_id.local_id.as_u32()));
                let optional = normalized_signature(self.tcx, self.key).is_ok_and(|sig| {
                    matches!(sig.output().kind(), ty::Adt(def, _)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
                });
                if optional {
                    let option = format!("Option<Vec<{payload_ty}>>");
                    Ok(block(&[format!(
                        "match {owner} {{ .{variant} {{ field0: baLoanVec }} => {{ let {idx_local}: u64 = {index}; if {idx_local} < baLoanVec.len() {{ {option}.Some([(baLoanVec[{idx_local}]).clone(), ({owner}).clone()]) }} else {{ {option}.None }} }}, _ => {option}.None }}"
                    )]))
                } else {
                    Ok(block(&[format!(
                        "match {owner} {{ .{variant} {{ field0: baLoanVec }} => {{ let {idx_local}: u64 = {index}; if {idx_local} < baLoanVec.len() {{ [(baLoanVec[{idx_local}]).clone(), ({owner}).clone()] }} else {{ assert false }} }}, _ => {{ assert false }} }}"
                    )]))
                }
            }
            crate::program::LoanProjectionKind::EnumVariantKeyed(_, None, ..) => {
                let body = self.tcx.hir_body_owned_by(self.key.id.expect_local());
                self.loan_claimed = true;
                let code = self.expr(body.value)?;
                if std::mem::take(&mut self.loan_claimed) {
                    return Err("unresolved mutable loan call".into());
                }
                Ok(code)
            }
            crate::program::LoanProjectionKind::EnumVariantKeyed(variant, Some(key_id), _, field) => {
                let payload_ty = self.ty(loan.payload)?;
                let option = format!("Option<Vec<{payload_ty}>>");
                let hir::Node::Expr(expr) = self.tcx.hir_node(*key_id) else {
                    return Err("loan key expression".into());
                };
                let argument = self.expr(expr)?;
                let key = self.unique_local("baLoanKey".into());
                let map = self.unique_local("baLoanMap".into());
                let at = self.unique_local("baLoanPosition".into());
                let pairs = field.as_ref().map_or_else(|| map.clone(), |name| format!("{map}.{name}"));
                let probe = Self::loan_tree_probe(&pairs, &at, &key);
                Ok(block(&[format!(
                    "match {owner} {{ .{variant} {{ field0: {map} }} => {{
    let {key} = {argument}
    {probe}
    if {at} < {pairs}.len() && {pairs}[{at}].0 == {key} {{
        {option}.Some([({pairs}[{at}].1).clone(), ({owner}).clone()])
    }} else {{ {option}.None }}
}}, _ => {option}.None }}"
                )]))
            }
            crate::program::LoanProjectionKind::EnumVariantKeyedInsert(variant, key_id, _, field, default_id, premutation) => {
                let payload_ty = self.ty(loan.payload)?;
                let hir::Node::Expr(key_expr) = self.tcx.hir_node(*key_id) else {
                    return Err("loan key expression".into());
                };
                let hir::Node::Expr(default_expr) = self.tcx.hir_node(*default_id) else {
                    return Err("loan default expression".into());
                };
                // Rust evaluates the probe key inside the entry call before
                // the or_insert argument, so bind them in that order.
                let argument = self.expr(key_expr)?;
                let default = self.expr(default_expr)?;
                let key = self.unique_local("baLoanKey".into());
                let map = self.unique_local("baLoanMap".into());
                let copy = self.unique_local("baLoanCopy".into());
                let at = self.unique_local("baLoanPosition".into());
                let default_local = self.unique_local("baLoanDefault".into());
                let ins = self.unique_local("baLoanInsert".into());
                let shift = self.unique_local("baLoanShift".into());
                let pairs = field.as_ref().map_or_else(|| map.clone(), |name| format!("{map}.{name}"));
                let probe = Self::loan_tree_probe(&pairs, &at, &key);
                let rebuild = field.as_ref().map_or_else(
                    || format!(".{variant}(move {ins})"),
                    |name| format!(
                        "{{ let {copy} = ({map}).clone(); {copy}.{name} = move {ins}; .{variant}({copy}) }}"
                    ),
                );
                let mut lines = Vec::new();
                if let Some((pre_variant, replacement_id)) = premutation {
                    let hir::Node::Expr(replacement_expr) = self.tcx.hir_node(*replacement_id) else {
                        return Err("loan premutation replacement".into());
                    };
                    let replacement = self.expr(replacement_expr)?;
                    // Run the re-varianting on the owned copy exactly where
                    // Rust runs it on the borrowed owner: before the probe.
                    lines.push(format!(
                        "match {owner} {{ .{pre_variant} => {{ {owner} = {replacement} }}, _ => () }}"
                    ));
                }
                // On a miss, insert the default into the owner snapshot at
                // the sorted position. The ordinary keyed writeback can then
                // rely on the key being present, while slot zero loans the
                // inserted default itself.
                lines.push(format!(
                    "match {owner} {{ .{variant} {{ field0: {map} }} => {{
    let {key} = {argument}
    let {default_local}: {payload_ty} = {default}
    {probe}
    if {at} < {pairs}.len() && {pairs}[{at}].0 == {key} {{
        [({pairs}[{at}].1).clone(), ({owner}).clone()]
    }} else {{
        let {ins} = ({pairs}).clone()
        {ins}.push((({key}).clone(), ({default_local}).clone()))
        let {shift}: u64 = {ins}.len() - 1
        while {shift} > {at} {{
            {ins}[{shift}] = ({ins}[{shift} - 1]).clone()
            {shift} = {shift} - 1
        }}
        {ins}[{at}] = (({key}).clone(), ({default_local}).clone())
        [({default_local}).clone(), {rebuild}]
    }}
}}, _ => {{ assert false }} }}"
                ));
                Ok(block(&lines))
            }
            crate::program::LoanProjectionKind::OptionalField(field) => {
                Ok(block(&[format!(
                    "match {owner}.{field} {{ .Some(value) => [(value).clone()], .None => {{ assert false }} }}"
                )]))
            }
        }
    }

    // Calls and method calls whose Rust result is a mutable unit reference
    // are represented as a one-element mutable slice. Only the call result
    // carries that representation; mutable reference parameters do not.
    fn mutable_unit_source(&self, expr: &'tcx Expr<'tcx>) -> Option<ty::Ty<'tcx>> {
        if !crate::types::mutable_unit(self.check.expr_ty(expr)) {
            return None;
        }
        let mut cursor = expr;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if let E::Path(ref path) = cursor.kind
            && let Res::Local(local) = self.check.qpath_res(path, cursor.hir_id)
            && self.unit_view_locals.contains(&local)
        {
            let ty::Ref(_, inner, hir::Mutability::Mut) = self.check.expr_ty(expr).kind() else {
                return None;
            };
            return Some(*inner);
        }
        let (id, args) = match cursor.kind {
            E::MethodCall(_, _, _, _) => {
                let id = self.check.type_dependent_def_id(cursor.hir_id)?;
                let args = self.check.node_args(cursor.hir_id);
                self.resolved(id, args)
            }
            E::Call(fun, _) => {
                let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
                    return None;
                };
                self.resolved(id, args.skip_binder())
            }
            _ => return None,
        };
        if !id.is_local() {
            return None;
        }
        let output = normalized_signature(
            self.tcx,
            Key {
                id,
                args: Some(args),
                array_views: 0,
            },
        )
        .ok()?
        .output();
        if !crate::types::mutable_unit(output) {
            return None;
        }
        let ty::Ref(_, inner, _) = output.kind() else {
            return None;
        };
        Some(*inner)
    }

    // Only a one-element slice can be forwarded or used to project fields.
    // Direct assignment also supports the map's (key, value) storage and
    // ordinary mutable unit views without a loan descriptor.
    fn index_mut_view(
        &mut self,
        cursor: &'tcx Expr<'tcx>,
        require_indexed: bool,
    ) -> Result<Option<(String, Option<crate::program::LoanProjectionKind>)>, String> {
        use crate::program::LoanProjectionKind;
        let E::Index(base, index, _) = cursor.kind else {
            return Ok(None);
        };
        let Some(id) = self.check.type_dependent_def_id(cursor.hir_id) else {
            return Ok(None);
        };
        if !self.tcx.trait_of_assoc(id).is_some_and(|tr| {
            self.tcx.is_lang_item(tr, crate::LangItem::IndexMut)
        }) {
            return Ok(None);
        }
        let (target, types) = self.resolved(id, self.check.node_args(cursor.hir_id));
        if !target.is_local() {
            return Ok(None);
        }
        let key = self.call_key(target, types)?;
        let Some(function) = self.program.functions.get(&key) else {
            // Retry once the concrete signature and its loan are available.
            if !key.is_original() && self.program.functions.contains_key(&Key::original(key.id)) {
                self.request = Some(key);
            }
            return Err("missing IndexMut instance".into());
        };
        let loan = function.loan_projection.as_ref().filter(|loan| loan.input == 0);
        if require_indexed
            && !loan.is_some_and(|loan| matches!(loan.kind, LoanProjectionKind::Indexed(_)))
        {
            return Ok(None);
        }
        if let Some(loan) = loan {
            if matches!(loan.kind, LoanProjectionKind::MapValue(_)) {
                if !self.local_field_place(base)
                    || self.check.expr_ty_adjusted(base).peel_refs() != self.check.expr_ty(base).peel_refs()
                {
                    return Err("computed map index owner".into());
                }
            } else if !matches!(loan.kind, LoanProjectionKind::Indexed(_))
                || loan.payload != self.check.expr_ty(cursor)
                || !self.local_field_place(base)
                || !crate::program::builtin_reborrow(self.check.expr_adjustments(base))
            {
                return Err("unproven indexed assignment loan".into());
            }
        }
        let kind = loan.map(|loan| loan.kind.clone());
        let outer = std::mem::replace(&mut self.loan_claimed, kind.is_some());
        let call = self.invoke_instantiated(key, &[base, index], None, Some(types), None, None);
        self.loan_claimed = outer;
        Ok(Some((call?, kind)))
    }

    fn projected_slot_field(
        &mut self,
        place: &'tcx Expr<'tcx>,
        arguments: &'tcx [Expr<'tcx>],
    ) -> Result<Option<(String, String)>, String> {
        let mut cursor = place;
        while let E::Field(parent, _) = cursor.kind {
            let receiver = self.check.expr_ty(parent);
            if !crate::program::builtin_reborrow(self.check.expr_adjustments(parent))
                || !matches!(receiver.peel_refs().kind(),
                    ty::Adt(def, _) if def.is_struct() && def.did().is_local())
                || (receiver.is_ref() && !matches!(parent.kind, E::Call(..) | E::MethodCall(..)))
            {
                return Ok(None);
            }
            cursor = parent;
        }
        if cursor.hir_id == place.hir_id {
            return Ok(None);
        }
        let (name, view) = if let Some((view, _)) = self.index_mut_view(cursor, true)? {
            (self.unique_local(format!("baSlot{}", cursor.hir_id.local_id.as_u32())), view)
        } else if let Some((loan, _)) = self.loan_source(cursor)
            && matches!(loan.kind, crate::program::LoanProjectionKind::Indexed(_))
            && let Some((name, view, writeback, None)) = self.mutable_loan_receiver(cursor, arguments)?
            && writeback.is_empty()
        {
            (name, view)
        } else {
            return Ok(None);
        };
        let mut setup = Vec::new();
        self.loan_receivers.insert(cursor.hir_id, format!("{name}[0]"));
        let field = self.exclusive_place(place, &mut setup);
        self.loan_receivers.remove(&cursor.hir_id);
        if !setup.is_empty() {
            return Err("computed slot field".into());
        }
        Ok(Some((format!("let {name} = {view}"), field?.ok_or("slot field")?)))
    }

    // An overloaded `IndexMut` place can still be exact when the translated
    // method returns Blood's one-element mutable view. Bind the view once,
    // then write element zero: this preserves the write-through connection.
    fn overloaded_index_assignment(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let mut cursor = place;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if let E::Index(base, key, _) = cursor.kind
            && crate::types::mutable_slice(self.check.expr_ty(base))
            && self.fixed_local(base)
            && self.mutable_parameter_root(base)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(base))
            && self.check.expr_adjustments(key).is_empty()
            && self.check.expr_ty(cursor).is_primitive()
            && !wide_int(self.check.expr_ty(cursor))
            && self.fixed_local(key)
            && self.check.expr_ty(key).is_adt()
            && self.program.types.is_copy(self.check.expr_ty(key))
            && self.program.types.owned_snapshot_data(self.check.expr_ty(key))
            && let Some(method) = self.check.type_dependent_def_id(cursor.hir_id)
            && self.tcx.trait_of_assoc(method).is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::IndexMut))
        {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let Some(instance) = ty::Instance::try_resolve(
                self.tcx, env, method, self.check.node_args(cursor.hir_id),
            ).ok().flatten() else { return Err("unresolved slice IndexMut".into()) };
            let ty::InstanceKind::Item(target) = instance.def else {
                return Err("slice IndexMut shim".into());
            };
            if !target.is_local() {
                let n = cursor.hir_id.local_id.as_u32();
                let first = self.unique_local(format!("baAssigned{n}"));
                let at = self.unique_local(format!("baIndex{n}"));
                let element = self.ty(self.check.expr_ty(cursor))?;
                let rhs = self.value(value)?;
                let index = self.mir_mut_call(
                    target, instance.args, cursor, &[base, key], None, None,
                    mir_inline::MutCall::SliceIndex,
                )?.ok_or("unproven slice IndexMut")?;
                let owner = self.expr(base)?;
                return Ok(Some(block(&[
                    format!("let {first}: {element} = {rhs}"),
                    format!("let {at}: u64 = {index}"),
                    format!("{owner}[{at}] = {first}"),
                ])));
            }
        }
        let Some((view, kind)) = self.index_mut_view(cursor, false)? else {
            return Ok(None);
        };
        let binding = self.unique_local(format!("baIndexAssign{}", place.hir_id.local_id.as_u32()));
        let (annotation, slot) = if let Some(kind @ crate::program::LoanProjectionKind::MapValue(_)) = kind
        {
            (String::new(), kind.slot(&binding))
        } else {
            let item = self.check.expr_ty(cursor);
            let element = self.ty(item.peel_refs())?;
            // Writing through a returned slice requires a plain stored item.
            // Copy alone also admits handles carrying an immutable loan.
            if matches!(item.kind(), ty::Param(_)) {
                self.storable.insert(element.clone());
            }
            (format!(": [{element}]"), format!("{binding}[0]"))
        };
        // Rust evaluates the RHS before the index expression. Infer the
        // pair view from the call, including under generic substitution.
        let first = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
        let rhs = if wide_int(self.check.expr_ty(place)) {
            format!("let {first}: (u64, u64) = {}", self.wide_value(value)?)
        } else {
            format!("let {first} = {}", self.value(value)?)
        };
        Ok(Some(block(&[
            rhs,
            format!("let {binding}{annotation} = {view}"),
            format!("{slot} = {first}"),
        ])))
    }

    fn mutable_unit_place(
        &mut self,
        place: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let mut cursor = place;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::Unary(UnOp::Deref, inner) = cursor.kind else {
            return Ok(None);
        };
        let Some(element) = self.mutable_unit_source(inner) else {
            return Ok(None);
        };
        let code = self.expr(inner)?;
        let ty = self.program.types.blood(element)?;
        Ok(Some((code, ty)))
    }

    fn mutable_parameter_root(&self, place: &'tcx Expr<'tcx>) -> bool {
        let Some(root) = self.place_root(place) else { return false };
        self.tcx.hir_body_owned_by(self.id.expect_local()).params.iter().any(|param| {
            matches!(param.pat.kind, PatKind::Binding(_, local, _, None) if local == root)
                && matches!(self.check.pat_ty(param.pat).kind(), ty::Ref(_, _, hir::Mutability::Mut))
        })
    }

    // A mutable reference to one contiguous element leaves the function as a
    // one-element mutable slice. Blood then keeps the exact write-through
    // connection without needing a general mutable scalar reference type.
    fn mutable_unit_return(&mut self, expr: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let output = normalized_signature(self.tcx, self.key)?.output();
        if !crate::types::mutable_unit(output) {
            return Ok(None);
        }
        let mut cursor = expr;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        if let E::MethodCall(_, owner, _, _) = cursor.kind
            && self.mutable_unit_source(cursor) == Some(output.peel_refs())
            && self.fixed_local(owner)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
            && self.mutable_parameter_root(owner)
        {
            return self.expr(cursor).map(Some);
        }
        let E::AddrOf(_, hir::Mutability::Mut, place) = cursor.kind else {
            return Err("mutable unit view source".into());
        };
        let E::Index(base, index, _) = place.kind else {
            return Err("mutable unit view place".into());
        };
        // A parametric or scalar IndexMut output already uses the same
        // mutable unit view ABI. Root the reborrow in a mutable parameter
        // and forward the selected implementation, including its effects.
        if self.check.expr_ty(place) == output.peel_refs()
            && self.local_field_place(base)
            && crate::program::builtin_reborrow(self.check.expr_adjustments(base))
            && self.mutable_parameter_root(base)
            && let Some((view, None)) = self.index_mut_view(place, false)?
        {
            return Ok(Some(view));
        }
        let base_ty = self.check.expr_ty(base).peel_refs();
        // Blood can hand out a mutable view of vector/slice storage. Array
        // storage works only while the element remains generic: a concrete
        // array projection is copied in Blood 0.0.19 and would come back as
        // an immutable view in the caller.
        let contiguous = matches!(base_ty.kind(), ty::Slice(_))
            || matches!(base_ty.kind(), ty::Array(element, _) if element.has_non_region_param())
            || base_ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()));
        if !contiguous {
            return Err("mutable unit view storage".into());
        }
        let element = match base_ty.kind() {
            ty::Array(element, _) | ty::Slice(element) => *element,
            ty::Adt(_, args) => args.type_at(0),
            _ => return Err("mutable unit view storage".into()),
        };
        let n = place.hir_id.local_id.as_u32();
        let name = self.unique_local(format!("baUnitView{n}"));
        let at = self.unique_local(format!("baUnitAt{n}"));
        let base_code = self.expr(base)?;
        let index_code = self.slice_bound(index)?;
        // A returned subslice must borrow the parameter directly. Binding
        // a temporary view here would make the loan escape that local.
        if matches!(base_ty.kind(), ty::Slice(_))
            && matches!(base.kind, E::Path(_))
            && self.mutable_parameter_root(base)
        {
            return Ok(Some(block(&[
                format!("let {at}: u64 = {index_code}"),
                format!("{base_code}[{at}..{at} + 1]"),
            ])));
        }
        // A shared coercion to [T] loses the vector's write authority. Cut
        // the owner directly when reading the base has no side effects.
        if matches!(base_ty.kind(), ty::Adt(..)) && self.local_field_place(base) {
            return Ok(Some(block(&[
                format!("let {at}: u64 = {index_code}"),
                format!("{base_code}.slice_mut({at}, {at} + 1)"),
            ])));
        }
        Ok(Some(block(&[
            format!(
                "let {name}: [{}] = {base_code}",
                self.program.types.blood(element)?
            ),
            format!("let {at}: u64 = {index_code}"),
            format!("{name}[{at}..{at} + 1]"),
        ])))
    }

    fn indexed_loan_owner(&mut self, base: &'tcx Expr<'tcx>, root: hir::HirId) -> Code {
        if !matches!(self.check.expr_ty(base).peel_refs().kind(), ty::Adt(def, args)
            if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                && self.program.types.global_allocator(args))
            || self.place_root(base) != Some(root)
        {
            return Err("mutable loan projection".into());
        }
        let mut setup = Vec::new();
        let owner = self
            .exclusive_place(base, &mut setup)?
            .ok_or("mutable vector owner")?;
        if !setup.is_empty() {
            return Err("computed mutable vector owner".into());
        }
        Ok(owner)
    }

    fn indexed_loan_return(&mut self, expr: &'tcx Expr<'tcx>, root: hir::HirId) -> Code {
        match expr.kind {
            E::Match(_, arms, MatchSource::Normal) => {
                // Keep the ordinary match lowering for the discriminant,
                // patterns and guards. Only replace the returned places.
                self.return_arms
                    .extend(arms.iter().map(|arm| arm.body.hir_id));
                self.expr(expr)
            }
            E::Path(ref path)
                if let Res::Def(hir::def::DefKind::Ctor(..), ctor) =
                    self.check.qpath_res(path, expr.hir_id)
                    && self
                        .tcx
                        .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionNone) =>
            {
                Ok(".None".into())
            }
            E::Call(fun, [arg])
                if let E::Path(ref path) = fun.kind
                    && let Res::Def(hir::def::DefKind::Ctor(..), ctor) =
                        self.check.qpath_res(path, fun.hir_id)
                    && self
                        .tcx
                        .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome) =>
            {
                Ok(format!(".Some({})", self.indexed_loan_return(arg, root)?))
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place)
                if let E::Index(base, ..) = place.kind
                    && self.place_root(base) == Some(root)
                    && let Some((view, _)) = self.index_mut_view(place, true)? =>
            {
                Ok(view)
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place)
                if let E::Index(base, index, _) = place.kind
                    && self.check.expr_ty(index).is_usize() =>
            {
                let owner = self.indexed_loan_owner(base, root)?;
                let at = self.unique_local(format!("baIndex{}", place.hir_id.local_id.as_u32()));
                let value = self.slice_bound(index)?;
                Ok(block(&[
                    format!("let {at}: u64 = {value}"),
                    format!("{owner}.slice_mut({at}, {at} + 1)"),
                ]))
            }
            E::MethodCall(_, source, [index], _)
                if self.check.expr_ty(index).is_usize()
                    && self.check.expr_ty(expr) == self.check.expr_ty_adjusted(expr)
                    && self.check.type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["get_mut"])) =>
            {
                let source = match source.kind {
                    E::MethodCall(_, field, [], _) if self.program.functions[&self.key]
                        .field_slice.as_ref().is_some_and(|view| view.borrow == source.hir_id) => field,
                    _ if self.local_field_place(source) => source,
                    _ => return Err("mutable loan projection".into()),
                };
                let owner = self.indexed_loan_owner(source, root)?;
                let at = self.unique_local(format!("baIndex{}", expr.hir_id.local_id.as_u32()));
                let value = self.slice_bound(index)?;
                Ok(block(&[
                    format!("let {at}: u64 = {value}"),
                    format!(
                        "if {at} < {owner}.len() {{ .Some({owner}.slice_mut({at}, {at} + 1)) }} else {{ .None }}"
                    ),
                ]))
            }
            E::MethodCall(_, lookup, [], _)
                if self
                    .check
                    .type_dependent_def_id(expr.hir_id)
                    .is_some_and(|id| self.is_option_unwrap(id))
                    && let E::MethodCall(_, base, [], _) = lookup.kind
                    && self
                        .check
                        .type_dependent_def_id(lookup.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["last_mut"]))
                    && self.local_field_place(base)
                    && self.check.expr_ty(expr) == self.check.expr_ty_adjusted(expr) =>
            {
                let owner = self.indexed_loan_owner(base, root)?;
                // Capture the length after preceding mutations. Empty unwrap
                // traps before subtraction, and the range stays a live view.
                let end = self.unique_local(format!("baEnd{}", lookup.hir_id.local_id.as_u32()));
                Ok(block(&[
                    format!("let {end}: u64 = {owner}.len()"),
                    format!("assert {end} > 0"),
                    format!("{owner}.slice_mut({end} - 1, {end})"),
                ]))
            }
            E::MethodCall(segment, source, [fallback], _)
                if segment.ident.name.as_str() == "unwrap_or_else"
                    && let ty::Adt(option, _) = self.check.expr_ty(source).kind()
                    && self.tcx.is_lang_item(option.did(), crate::LangItem::Option) =>
            {
                self.unwrap_indexed_loan(source, fallback, root)
            }
            E::MethodCall(_, owner, _, _)
                if self.place_root(owner) == Some(root)
                    && self.fixed_local(owner)
                    && crate::program::builtin_reborrow(self.check.expr_adjustments(owner))
                    && matches!(self.check.expr_ty(expr).kind(), ty::Ref(_, _, hir::Mutability::Mut)) =>
            {
                // Invoking first requests any missing specialization. Only
                // propagate the slice after checking its concrete source.
                let claim = std::mem::replace(&mut self.loan_claimed, true);
                let result = self.expr(expr);
                self.loan_claimed = claim;
                let value = result?;
                let (loan, _) = self.loan_source(expr).ok_or("indexed loan callee")?;
                if loan.input != 0
                    || !matches!(loan.kind, crate::program::LoanProjectionKind::Indexed(_))
                    || loan.payload != self.check.expr_ty(expr).peel_refs()
                {
                    return Err("indexed loan source".into());
                }
                Ok(value)
            }
            _ => Err("mutable loan projection".into()),
        }
    }

    // Only a diverging fallback keeps the source of the returned view unique.
    fn unwrap_indexed_loan(
        &mut self,
        source: &'tcx Expr<'tcx>,
        fallback: &'tcx Expr<'tcx>,
        root: hir::HirId,
    ) -> Code {
        let E::MethodCall(_, owner, _, _) = source.kind else {
            return Err("expected mutable lookup".into());
        };
        let loan = self
            .check
            .type_dependent_def_id(source.hir_id)
            .and_then(|id| self.program.functions.get(&Key::original(id)))
            .and_then(|f| f.loan_projection.as_ref());
        if self.place_root(owner) != Some(root)
            || !matches!(
                loan,
                Some(crate::program::LoanProjection {
                    input: 0,
                    kind: crate::program::LoanProjectionKind::Indexed(_),
                    ..
                })
            )
        {
            return Err("mutable lookup source".into());
        }
        let E::Closure(closure) = fallback.kind else {
            return Err("mutable lookup fallback".into());
        };
        if !self
            .check
            .expr_ty(self.tcx.hir_body(closure.body).value)
            .is_never()
        {
            return Err("mutable lookup fallback loan".into());
        }
        self.loan_claimed = true;
        let option = self.expr(source)?;
        let mut setup = Vec::new();
        let missing = self.closure(fallback, &[], &mut setup)?;
        if !setup.is_empty() {
            return Err("mutable loan fallback captures".into());
        }
        let found = self.unique_local("baFound".into());
        Ok(format!(
            "match {option} {{ .Some({found}) => {found}, .None => {missing} }}"
        ))
    }

    // An if or match cannot carry an affine view to an enclosing clone.
    // Move the existing snapshot boundary to the selected arm's tail.
    // Blood copies the representation here, never Rust's Clone witness.
    fn optional_snapshot_arms(&mut self, expr: &'tcx Expr<'tcx>) -> bool {
        let function = &self.program.functions[&self.key];
        if !function.snapshot_text || function.shared_view_input.is_some()
            || !self.result_exits.contains(&expr.hir_id)
        {
            return false;
        }
        let ty::Adt(def, args) = self.check.expr_ty(expr).kind() else {
            return false;
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
            return false;
        }
        let ty::Ref(_, payload, hir::Mutability::Not) = *args.type_at(0).kind() else {
            return false;
        };
        let types = &self.program.types;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if payload.has_non_region_param()
            || !payload.is_sized(self.tcx, env)
            || !payload.is_freeze(self.tcx, env)
            || types.is_copy(payload)
            || types.has_observable_drop(payload, env)
            || !types.snapshot_cloneable_data(payload)
        {
            return false;
        }
        let mut mark = |arm: &Expr<'_>| {
            self.return_arms.insert(arm.peel_blocks().hir_id);
        };
        match expr.kind {
            E::If(_, yes, Some(no)) => {
                mark(yes);
                mark(no);
            }
            E::Match(_, arms, MatchSource::Normal) => {
                for arm in arms {
                    mark(arm.body);
                }
            }
            _ => return false,
        }
        true
    }

    fn return_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if let Some(loan) = &self.program.functions[&self.key].loan_projection
            && let crate::program::LoanProjectionKind::MapValue(lookup) = loan.kind
        {
            let (call, operation) = match expr.kind {
                _ if expr.hir_id == lookup => (expr, "optional_loan"),
                E::MethodCall(_, inner, _, _) if inner.hir_id == lookup => (inner, "required_loan"),
                _ => return Err("unproven map loan return".into()),
            };
            let E::MethodCall(_, receiver, args, _) = call.kind else {
                return Err("map lookup".into());
            };
            let map = self.check.expr_ty(receiver).peel_refs();
            if !self.local_field_place(receiver)
                || self.check.expr_ty_adjusted(receiver).peel_refs() != map
            {
                return Err("computed map loan owner".into());
            }
            return self.edit_map(receiver, map, operation, args);
        }
        if let Some(loan) = &self.program.functions[&self.key].loan_projection
            && let crate::program::LoanProjectionKind::Indexed(root) = loan.kind
        {
            return self.indexed_loan_return(expr, root);
        }
        if let Some(result) = self.mutable_loan_whole_return(expr)? {
            return Ok(result);
        }
        if let Some(result) = self.mutable_unit_return(expr)? {
            return Ok(result);
        }
        if let Some(result) = self.indexed_slice_return(expr)? {
            return Ok(result);
        }
        if self.program.functions[&self.key].snapshot_borrows {
            if let E::Match(_, arms, MatchSource::Normal) = expr.kind
                && pod::pod_byte_match(&self.check, expr)
            {
                self.return_arms.extend(arms.iter().map(|arm| arm.body.hir_id));
                return self.direct_value(expr);
            }
            if let Some(result) = self.pod_snapshot_return(expr)? {
                return Ok(result);
            }
            if let Some(result) = self.regrouped_slice_return(expr)? {
                return Ok(result);
            }
            if let Some(result) = self.virtual_slice_conversion_return(expr)? {
                return Ok(result);
            }
        }
        if self.optional_snapshot_arms(expr) {
            return self.direct_value(expr);
        }
        let result = self.direct_value(expr)?;
        let option_none = if let E::Path(ref path) = expr.kind {
            matches!(
                self.check.qpath_res(path, expr.hir_id),
                Res::Def(hir::def::DefKind::Ctor(..), id)
                    if self.tcx.is_lang_item(self.tcx.parent(id), crate::LangItem::OptionNone)
            )
        } else {
            false
        };
        let function = &self.program.functions[&self.key];
        if function.shared_view_input.is_none()
            && function.snapshot_text
            && !self.check.expr_ty(expr).is_never()
            && !option_none
        {
            let source = self.check.expr_ty(expr).peel_refs();
            let target = self.check.expr_ty_adjusted(expr).peel_refs();
            // expr has already checked and materialized a shared Path from
            // PathBuf, rejecting custom coercions and mutable views.
            if let Some(def) = target.ty_adt_def()
                && !crate::types::is_std_path(self.tcx, def.did())
                && source != target
                && self.check.expr_adjustments(expr).iter().any(|adj| {
                    matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                })
            {
                return Err("overloaded snapshot dereference".into());
            }
            if function.snapshot_borrows
                && let ty::Ref(_, inner, hir::Mutability::Not) =
                    self.check.expr_ty_adjusted(expr).kind()
                && let ty::Slice(element) = inner.kind()
            {
                // A literal can initialize the owned Vec directly. Cloning a
                // typed slice, however, only clones the view in Blood.
                if matches!(expr.peel_borrows().kind, E::Array(_)) {
                    return Ok(result);
                }
                let name = self.unique_local(format!("baSlice{}", expr.hir_id.local_id.as_u32()));
                let item = self.program.types.snapshot_type(*element)?;
                return Ok(block(&[
                    format!("let {name}: [{item}] = {result}"),
                    format!("{name}.to_vec()"),
                ]));
            }
            return Ok(format!("({result}).clone()"));
        }
        Ok(result)
    }

    fn path(&mut self, e: &'tcx Expr<'tcx>, path: &hir::QPath<'_>) -> Code {
        if matches!(self.check.expr_ty(e).kind(), ty::FnDef(..))
            && matches!(self.check.expr_ty_adjusted(e).kind(), ty::FnPtr(..))
        {
            // Stored Blood fn values use view parameters. Require a scalar
            // result and scalar or borrowed text inputs before reusing the
            // callback checks for effects and generic arguments.
            if !self.program.types.snapshot_cloneable_data(self.check.expr_ty_adjusted(e)) {
                return Err("unsupported function callback".into());
            }
            return self.function_value(e, None);
        }
        match self.check.qpath_res(path, e.hir_id) {
            Res::Local(id) if self.fmt_debug_builders.contains_key(&id) => {
                Err("escaping debug builder".into())
            }
            Res::Local(id) if self.local_closures.contains_key(&id) => {
                Err("escaping closure".into())
            }
            Res::Local(id) if self.char_cursors.contains_key(&id) => {
                Err("escaping peekable char indices".into())
            }
            Res::Local(id) if self.text_splits.contains(&id) => {
                Err("escaping split iterator".into())
            }
            Res::Local(id) if self.symbolic_rows.contains_key(&id) => {
                Err("escaping symbolic row view".into())
            }
            Res::Local(id) if self.array_chunks.contains_key(&id) => {
                self.materialize_array_chunks(id, e.hir_id)
            }
            Res::Local(id) if self.mutable_array_chunks.contains_key(&id) => {
                Err("mutable array chunk value".into())
            }
            Res::Local(id) if self.counted_loans.contains_key(&id) => {
                Err("escaping counted loan".into())
            }
            Res::Local(id) if self.directed.rows.contains(&id) => {
                Err("escaping directional cursor".into())
            }
            Res::Local(id) if self.mutable_slice_chunks.contains_key(&id) => {
                Err("mutable slice chunk value".into())
            }
            Res::Local(id) if self.mutable_array_views.contains_key(&id)
                || self.mutable_tail_views.contains_key(&id) =>
            {
                Err("mutable chunk view value".into())
            }
            Res::Local(id) if self.mutable_range_aliases.contains_key(&id)
                && !self.bindings.contains_key(&id) =>
            {
                Err("mutable split view value".into())
            }
            Res::Local(id) if self.byte_const_sources.contains_key(&id) => {
                Err("immutable byte pointer value".into())
            }
            Res::Local(id) if self.byte_cursors.contains_key(&id) => {
                Err("raw byte cursor value".into())
            }
            Res::Local(id) => {
                let name = self
                    .bindings
                    .get(&id)
                    .cloned()
                    .unwrap_or_else(|| self.local_name(id));
                if self.own_text_views && self.text_view_local(id) {
                    Ok(format!("({name}).to_owned()"))
                } else {
                    Ok(name)
                }
            }
            // In an impl, the value path Self resolves to the impl, not
            // the constructor DefId. Only a unit struct constructs a value
            // here. A tuple constructor would be a function item.
            Res::SelfCtor(_) => {
                let ty = self.check.expr_ty(e);
                if let ty::Adt(def, _) = ty.kind()
                    && def.did().is_local()
                    && def.is_struct()
                    && def.non_enum_variant().ctor_kind() == Some(hir::def::CtorKind::Const)
                    && !def.has_dtor(self.tcx)
                {
                    Ok(format!("{} {{}}", self.constructor_name(e)?))
                } else {
                    Err("unsupported Self constructor".into())
                }
            }
            Res::Def(hir::def::DefKind::Ctor(..), id) => {
                if self.check.expr_ty(e).is_phantom_data() {
                    return Ok("()".into());
                }
                let parent = self.tcx.parent(id);
                if self.tcx.def_kind(parent) == hir::def::DefKind::Variant {
                    let enum_id = self.tcx.parent(parent);
                    if crate::types::is_io_error_kind(self.tcx, enum_id) {
                        return Ok(format!(
                            "BaIoErrorKind.{}",
                            ident(self.tcx.item_name(parent))
                        ));
                    }
                }
                let name = self.constructor_name(e)?;
                if self.tcx.def_kind(parent) == hir::def::DefKind::Variant {
                    Ok(format!("{name}.{}", ident(self.tcx.item_name(parent))))
                } else {
                    Ok(format!("{name} {{}}"))
                }
            }
            Res::Def(hir::def::DefKind::AssocConst, id) => self.associated_constant(id, e),
            Res::Def(hir::def::DefKind::Const, id) => self.constant(id),
            Res::Def(DefKind::Static { .. }, id)
                if self.program.types.global_objects.contains_key(&id) =>
            {
                self.global_object_access(id, None)
            }
            Res::Def(hir::def::DefKind::Static { .. }, id) => self.constant(id),
            Res::Def(hir::def::DefKind::ConstParam, id) => self.const_param(id),
            Res::Def(_, _id) if matches!(self.check.expr_ty(e).kind(), ty::FnDef(..)) => {
                self.function_value(e, None)
            }
            Res::Def(_, id) => Err(format!("value {}", self.tcx.def_path_str(id))),
            _ => Err("unresolved value".into()),
        }
    }

    fn reads_storage(&self, expr: &'tcx Expr<'tcx>) -> bool {
        // Unit constructors such as None are paths too, but already
        // produce a fresh value. Only clone reads from existing storage.
        match expr.kind {
            E::Path(ref path) => matches!(
                self.check.qpath_res(path, expr.hir_id),
                Res::Local(_) | Res::Def(hir::def::DefKind::Static { .. }, _)
            ),
            E::Field(..) | E::Index(..) | E::Unary(UnOp::Deref, _) => true,
            _ => false,
        }
    }

    // Static strings and symbolic arrays have owning Blood representations.
    // Copy reads of places at value boundaries, never on a write target.
    fn needs_owned_copy(&self, expr: &'tcx Expr<'tcx>) -> bool {
        if !self.reads_storage(expr) {
            return false;
        }
        let ty = self.check.expr_ty_adjusted(expr);
        if self.program.types.copies_static_text(ty) {
            return true;
        }
        let symbolic_array = matches!(ty.kind(), ty::Array(_, len)
            if matches!(len.kind(), ty::ConstKind::Param(_)));
        let symbolic_element = matches!(ty.kind(), ty::Param(_))
            && matches!(expr.kind, E::Index(base, ..)
                if matches!(self.check.expr_ty(base).kind(), ty::Array(_, len)
                    if matches!(len.kind(), ty::ConstKind::Param(_))));
        // A generic item read from an indexed child can keep a Blood view
        // live across a later edit of the vector. Materialize the Rust Copy
        // at the value boundary, without calling the user's Clone witness.
        let tree_element = matches!(ty.kind(), ty::Param(_))
            && matches!(expr.kind, E::Index(base, ..)
                if matches!(base.kind, E::Field(owner, _)
                    if self.program.types.tree(self.check.expr_ty(owner).peel_refs()).is_some()));
        // A generic Copy record indexed from a Vec is still a Blood view.
        // Own the record before mutating its source or returning an array.
        let record_element = ty.has_non_region_param()
            && matches!(ty.kind(), ty::Adt(def, _) if def.did().is_local())
            && matches!(expr.kind, E::Index(base, ..)
                if self.program.types.vec_element(self.check.expr_ty(base).peel_refs()) == Some(ty))
            && self.program.types.is_copy(ty);
        (symbolic_array || symbolic_element || tree_element || record_element)
            && self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                ty,
            )
    }

    fn text_copy_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if let Some(copy) = self.array_read_copy(expr)? {
            return Ok(copy);
        }
        let code = self.expr(expr)?;
        if self.needs_owned_copy(expr) {
            return Ok(format!("({code}).clone()"));
        }
        Ok(code)
    }

    // Only the parameter itself changes representation. A nested array such
    // as x[side_effect()] still has its fixed type and uses normal assignment.
    fn whole_array_view(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, Ty<'tcx>, u64)>, String> {
        if self.key.array_views == 0 {
            return Ok(None);
        }
        let mut value = e;
        while let E::Use(inner, _) | E::DropTemps(inner) = value.kind {
            value = inner;
        }
        let E::Unary(UnOp::Deref, reference) = value.kind else {
            return Ok(None);
        };
        let ty::Ref(_, array, hir::Mutability::Mut) = self.check.expr_ty(reference).kind() else {
            return Ok(None);
        };
        if !matches!(array.kind(), ty::Array(..)) || self.check.expr_ty(value) != *array {
            return Ok(None);
        }
        let Some(reference) = self.array_view_root(reference)? else {
            return Ok(None);
        };
        let Some(count) = self.array_view_copy_len(reference)? else {
            return Ok(None);
        };
        Ok(Some((reference, *array, count)))
    }

    // A reborrow still denotes the whole slice. An indexed array or field
    // has its own fixed type even when its root parameter is a slice.
    fn array_view_root(
        &self,
        mut arg: &'tcx Expr<'tcx>,
    ) -> Result<Option<&'tcx Expr<'tcx>>, String> {
        if self.key.array_views == 0 {
            return Ok(None);
        }
        loop {
            match arg.kind {
                E::Use(inner, _)
                | E::DropTemps(inner)
                | E::AddrOf(hir::BorrowKind::Ref, _, inner)
                | E::Unary(UnOp::Deref, inner) => arg = inner,
                E::Block(block, None) if block.stmts.is_empty() => {
                    arg = block.expr.ok_or("missing array reference")?;
                }
                E::Block(..) | E::If(..) | E::Match(..) => {
                    return Err("computed array view place".into());
                }
                E::Path(_) if self.origin(arg).is_some_and(|index| self.key.array_view(index)) => {
                    return Ok(Some(arg));
                }
                _ => return Ok(None),
            }
        }
    }

    fn array_view_copy_len(&self, arg: &'tcx Expr<'tcx>) -> Result<Option<u64>, String> {
        let ty::Ref(_, array, _) = self.check.expr_ty_adjusted(arg).kind() else {
            return Ok(None);
        };
        let ty::Array(element, len) = array.kind() else {
            return Ok(None);
        };
        if self.array_view_root(arg)?.is_none() {
            return Ok(None);
        }
        let count = crate::types::array_len(self.tcx, *len).ok_or("unknown array view length")?;
        if count > 64
            || element
                .walk()
                .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
        {
            return Err("mutable array view copy".into());
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if !self.tcx.type_is_copy_modulo_regions(env, *array) {
            return Err("mutable array view copy".into());
        }
        Ok(Some(count))
    }

    fn array_read_copy(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        // Materialize a slice only when Rust reads the entire array by value.
        // Indexing and reborrowing must still address the original storage.
        if let E::Unary(UnOp::Deref, source) = e.kind
            && self.check.expr_ty(source).is_ref()
            && let ty::Array(element, size) = *self.check.expr_ty_adjusted(e).kind()
            && matches!(size.kind(), ty::ConstKind::Param(_))
        {
            if self.program.types.borrowed(element)
                || !self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    self.check.expr_ty(e),
                )
            {
                return Err("symbolic array dereference".into());
            }
            return Ok(Some(format!("({}).to_vec()", self.expr(source)?)));
        }
        let Some((reference, _, count)) = self.whole_array_view(e)? else {
            return Ok(None);
        };
        let place = self.expr(reference)?;
        Ok(Some(self.array_view_snapshot(&place, count, e)))
    }

    fn array_view_snapshot(&self, place: &str, count: u64, e: &Expr<'tcx>) -> String {
        let held = self.unique_local(format!("baArrayPlace{}", e.hir_id.local_id.as_u32()));
        let elements: Vec<String> = (0..count).map(|index| format!("{held}[{index}]")).collect();
        block(&[
            format!("let {held} = {place}"),
            format!("assert {held}.len() == {count}"),
            format!("[{}]", elements.join(", ")),
        ])
    }

    // In a dedicated array-view variant, replacing `*x` must overwrite the
    // borrowed elements. Binding the array first preserves Rust's RHS-first
    // assignment order and also handles a RHS read from the same elements.
    fn mutable_array_whole_assignment(
        &mut self,
        place: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if let E::Unary(UnOp::Deref, reference) = place.kind
            && self.check.expr_ty(reference).is_mutable_ptr()
            && let ty::Array(element, size) = *self.check.expr_ty(place).kind()
            && let ty::ConstKind::Param(length) = size.kind()
        {
            // A slice assignment would rebind the view. Overwrite the
            // caller's elements from a fully evaluated, independent RHS.
            if self.expr_local(reference).is_none()
                || !self.program.types.is_copy(element)
                || self.program.types.borrowed(element)
            {
                return Err("symbolic array assignment".into());
            }
            let suffix = place.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baArrayAssigned{suffix}"));
            let index = self.unique_local(format!("baArrayIndex{suffix}"));
            let length = type_param_name(length.name, length.index);
            let array = self.ty(self.check.expr_ty(place))?;
            let rhs = self.value(value)?;
            let dest = self.expr(reference)?;
            return Ok(Some(block(&[
                format!("let {source}: {array} = {rhs}"),
                format!("assert {dest}.len() == BaConst_usize.value<{length}>()"),
                format!("assert {source}.len() == {dest}.len()"),
                format!("for {index} in 0..{source}.len() {{ {dest}[{index}] = {source}[{index}] }}"),
            ])));
        }
        let Some((reference, array, count)) = self.whole_array_view(place)? else {
            return Ok(None);
        };
        let array_ty = self.ty(array)?;
        let first = self.unique_local(format!(
            "baArrayAssigned{}",
            place.hir_id.local_id.as_u32()
        ));
        let value = self.value(value)?;
        let reference = self.expr(reference)?;
        let mut lines = vec![
            format!("let {first}: {array_ty} = {value}"),
            format!("assert {reference}.len() == {count}"),
        ];
        for index in 0..count {
            lines.push(format!("{reference}[{index}] = {first}[{index}]"));
        }
        Ok(Some(block(&lines)))
    }

    // A record containing a slice remains a view even after a whole-record
    // clone in Blood. For a formatter's temporary wrapper, keep the slice
    // borrowed from the same local and snapshot only the owned fields.
    fn fmt_record_snapshot(
        &mut self,
        ty: Ty<'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let ty::Adt(def, args) = *ty.kind() else { return Ok(None) };
        let types = &self.program.types;
        if !def.did().is_local()
            || !def.is_struct()
            || def.non_enum_variant().ctor_kind().is_some()
            || def.has_dtor(self.tcx)
            || types.is_partial_view(ty)
            || args.iter().any(|arg| arg.as_region().is_none())
            || types.tree(ty).is_some()
        {
            return Ok(None);
        }
        let mut fields = Vec::new();
        for field in def.non_enum_variant().fields.iter() {
            let field_ty = field.ty(self.tcx, args).skip_normalization();
            let slice = crate::types::shared_slice(field_ty);
            if !slice && types.borrowed(field_ty) {
                return Ok(None);
            }
            fields.push((ident(field.name), slice, types.is_copy(field_ty)));
        }
        if !fields.iter().any(|(_, slice, _)| *slice) {
            return Ok(None);
        }
        let local = self.expr(expr)?;
        let entries = fields.into_iter().map(|(name, slice, copy)| {
            let suffix = if slice || copy { "" } else { ".clone()" };
            format!("{name}: {local}.{name}{suffix}")
        }).collect::<Vec<_>>();
        Ok(Some(format!("{} {{ {} }}", self.ty(ty)?, entries.join(", "))))
    }

    // A read parameter in Blood is a view. Explicitly copy generic
    // aggregates before storing them or taking ownership of a match payload.
    fn value(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        if let Some(copy) = self.array_read_copy(e)? {
            return Ok(copy);
        }
        if self.contains_text_view(e) {
            return self.owned_text_expr(e);
        }
        let code = self.expr(e)?;
        let adjusted_ty = self.check.expr_ty_adjusted(e);
        if self.program.types.snapshot_ref(adjusted_ty) || self.needs_owned_copy(e) {
            return Ok(format!("({code}).clone()"));
        }
        let ty = self.check.expr_ty(e);
        if let ty::Adt(def, args) = ty.kind()
            && (def.did().is_local() || self.program.types.external_type(def.did()).is_ok())
            && args.types().next().is_some()
            && self.program.types.is_copy(ty)
        {
            return Ok(format!("({code}).clone()"));
        }
        // A view read of a Copy-bound generic element keeps the borrow in
        // blood unless the data is copied out; cloning an owned Copy value
        // is a no-op semantically, so consuming positions stay exact either
        // way.
        if matches!(self.check.expr_ty(e).peel_refs().kind(), ty::Param(_))
            && self
                .program
                .types
                .is_copy(self.check.expr_ty(e).peel_refs())
            && matches!(e.kind, E::Index(..))
        {
            return Ok(format!("({code}).clone()"));
        }
        Ok(code)
    }

    fn plain_default(&self, ty: Ty<'tcx>) -> Option<String> {
        match ty.kind() {
            // Only composites peel: a reference to an array or tuple is
            // already value-erased everywhere in this translation model,
            // while a scalar reference can be a live view of a local, where
            // a detached copy would lose later writes.
            ty::Ref(_, inner, hir::Mutability::Not)
                if matches!(inner.kind(), ty::Array(..) | ty::Tuple(..)) =>
            {
                self.plain_default(*inner)
            }
            ty::Array(inner, len) => {
                let count = len.try_to_target_usize(self.tcx)?;
                if count == 0 || count > 64 {
                    return None;
                }
                let value = self.plain_default(*inner)?;
                Some(format!("[{}]", vec![value; count as usize].join(", ")))
            }
            ty::Tuple(fields) if fields.len() == 1 => {
                let part = self.plain_default(fields[0])?;
                Some(format!("(BaTuple1 {{ field0: {part} }})"))
            }
            ty::Tuple(fields) if !fields.is_empty() => {
                let parts = fields
                    .iter()
                    .map(|field| self.plain_default(field))
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("({})", parts.join(", ")))
            }
            _ => scalar_default(ty).map(str::to_string),
        }
    }

    // A debug assertion can format an integer local without invoking user
    // code. Keep the failure condition, omitting the Rust diagnostic text.
    fn integer_debug_panic(&self, branch: &Expr<'tcx>) -> bool {
        let from_debug_assert = branch
            .span
            .macro_backtrace()
            .filter_map(|expansion| expansion.macro_def_id)
            .any(|id| {
                self.tcx
                    .is_diagnostic_item(rustc_span::sym::debug_assert_macro, id)
            });
        if !from_debug_assert {
            return false;
        }
        if let E::Block(outer, None) = branch.kind
            && outer.stmts.is_empty()
            && let Some(inner) = outer.expr
            && let E::Block(body, None) = inner.kind
            && body.expr.is_none()
            && let [stmt] = body.stmts
            && let StmtKind::Semi(call) = stmt.kind
            && let E::Call(fun, [message]) = call.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_lang_item(id, crate::LangItem::PanicFmt)
        {
            return self.formats_integer_local(message);
        }
        false
    }

    fn formats_integer_local(&self, message: &Expr<'tcx>) -> bool {
        // rustc expands format_args! into two lets. The first collects the
        // argument expressions, which must be safe to omit on the panic path.
        if let E::Block(args, None) = message.kind
            && let [inputs, _] = args.stmts
            && let StmtKind::Let(local) = inputs.kind
            && let Some(tuple) = local.init
            && let E::Tup([arg]) = tuple.kind
            && let E::AddrOf(_, _, val) = arg.kind
            && let E::Path(ref path) = val.kind
            && matches!(self.check.qpath_res(path, val.hir_id), Res::Local(_))
        {
            return self.check.expr_ty(val).is_integral();
        }
        false
    }

    // A path can stand for an indexed access or other substituted expression.
    // Only plain scalar names and literals are safe to repeat or skip. Integer
    // literals need their type back when the typed let disappears.
    fn scalar_atom(&self, expr: &Expr<'tcx>, value: &str, ty: &str) -> Option<String> {
        let source = self.check.expr_ty(expr);
        if !(source.is_numeric() || source.is_bool() || source.is_char()) || wide_int(source) {
            return None;
        }
        match expr.kind {
            E::Lit(_) if source.is_integral() || source.is_char() => Some(format!("{value}{ty}")),
            E::Lit(_) => Some(value.to_owned()),
            E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_))
                    && plain_name(value) =>
            {
                Some(value.to_owned())
            }
            _ => None,
        }
    }

    fn scalar_conversion(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        if wide_int(source) || wide_int(dest) {
            return self.wide_cast(arg, dest);
        }
        let target = self.ty(dest)?;
        let value = self.expr(arg)?;
        if source.is_bool() && dest.is_numeric() {
            let suffix = if dest.is_floating_point() {
                format!(".0{target}")
            } else {
                target
            };
            return Ok(format!("(if {value} {{ 1{suffix} }} else {{ 0{suffix} }})"));
        }
        let source = self.ty(source)?;
        if target == source {
            return Ok(value);
        }
        if let Some(atom) = self.scalar_atom(arg, &value, &source) {
            return Ok(format!("{atom}.to_{target}()"));
        }
        if matches!(arg.kind, E::MethodCall(..) | E::Cast(..)) && self.simple_integer_chain(arg) {
            return Ok(format!("{value}.to_{target}()"));
        }
        // A method receiver supplies no type context for e.g. -1 as u64.
        let temp = self.unique_local("baCast".into());
        Ok(block(&[
            format!("let {temp}: {source} = {value}"),
            format!("{temp}.to_{target}()"),
        ]))
    }

    // A unit break from a while body to its immediate enclosing loop
    // needs a second break after the inner loop has finished its cleanups.
    fn break_from_while(&mut self, e: &Expr<'tcx>, dest: &hir::Destination) -> Code {
        let target = dest.target_id.map_err(|_| "unresolved loop label")?;
        if self.loop_labels.get(&target).map(|depth| *depth + 1) != Some(self.loop_depth) {
            return Err("nonlocal break".into());
        }
        let flag = self.unique_local(format!("baOuterBreak{}", e.hir_id.local_id.as_u32()));
        let Some((depth, exit)) = &mut self.while_exit else {
            return Err("unsupported labeled break".into());
        };
        if *depth != self.loop_depth {
            return Err("unsupported labeled break".into());
        }
        let flag = exit.get_or_insert(flag);
        Ok(block(&[format!("{flag} = true"), "break".into()]))
    }

    fn loop_jump(&self, dest: &hir::Destination) -> bool {
        if dest.label.is_none() {
            return true;
        }
        let Ok(target) = dest.target_id else {
            return false;
        };
        self.loop_labels.get(&target) == Some(&self.loop_depth)
    }

    fn labeled<T>(
        &mut self,
        id: hir::HirId,
        labeled: bool,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.loop_depth += 1;
        if labeled {
            self.loop_labels.insert(id, self.loop_depth);
        }
        let result = f(self);
        if labeled {
            self.loop_labels.remove(&id);
        }
        self.loop_depth -= 1;
        result
    }

    fn loop_block(&mut self, id: hir::HirId, labeled: bool, b: &'tcx hir::Block<'tcx>) -> Code {
        self.labeled(id, labeled, |this| this.statements(b))
    }

    fn loop_body(&mut self, id: hir::HirId, labeled: bool, body: &'tcx Expr<'tcx>) -> Code {
        self.labeled(id, labeled, |this| this.expr(body))
    }

    fn partial_range(&self, index: &'tcx Expr<'tcx>) -> bool {
        let ty::Adt(def, _) = self.check.expr_ty(index).kind() else {
            return false;
        };
        use crate::LangItem::{Range, RangeFrom, RangeInclusiveStruct, RangeTo, RangeToInclusive};
        [Range, RangeFrom, RangeInclusiveStruct, RangeTo, RangeToInclusive]
            .iter()
            .any(|&item| self.tcx.is_lang_item(def.did(), item))
    }

    fn builtin_index(&self, base: &'tcx Expr<'tcx>, index: &'tcx Expr<'tcx>) -> bool {
        self.check.expr_ty(index) == self.tcx.types.usize
            && match self.check.expr_ty(base).peel_refs().kind() {
                ty::Slice(_) | ty::Array(..) => true,
                // Box<[T]> uses the built-in slice index through Box's
                // dereference. The type renderer stores this slice as Vec<T>.
                ty::Adt(def, args) if def.is_box() => {
                    self.program.types.global_allocator(args) && args.type_at(0).is_slice()
                }
                ty::Adt(def, _) => self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()),
                _ => false,
            }
    }

    // A shared slice snapshot and a copied Box<[T; N]> both support
    // indexed reads. Neither proves a writable place.
    fn snapshot_index(&self, base: &Expr<'tcx>, index: &Expr<'tcx>, result: Ty<'tcx>) -> bool {
        if self.check.expr_ty(index) != self.tcx.types.usize {
            return false;
        }
        let types = &self.program.types;
        let container = self.check.expr_ty(base).peel_refs();
        let element = if let Some(element) = types.shared_handle_slice_element(container) {
            element
        } else if let Some(inner) = types.boxed_value(container)
            && let ty::Array(element, _) = *inner.kind()
            && self.box_copy_adjustment(base)
        {
            element
        } else {
            return false;
        };
        element == result && types.is_copy(element)
    }

    pub(super) fn byte_text_view(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(receiver).peel_refs();
        let text = ty.is_str()
            || crate::types::cow_str(self.tcx, ty)
            || ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String));
        if !text
            || self
                .check
                .type_dependent_def_id(expr.hir_id)
                .is_none_or(|id| self.tcx.item_name(id).as_str() != "as_bytes")
        {
            return Ok(None);
        }
        let value = self.expr(expr)?;
        let name = self.unique_local(format!("baByteText{}", expr.hir_id.local_id.as_u32()));
        Ok(Some(block(&[format!("let {name}: [u8] = {value}"), name])))
    }

    // Without a typed context Blood treats as_bytes() as str. Indexing
    // must also allow offsets inside a multi-byte UTF-8 character.
    fn slice_operand(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        match self.byte_text_view(expr)? {
            Some(view) => Ok(view),
            None => self.expr(expr),
        }
    }

    fn contains_partial_slice(&self, expr: &'tcx Expr<'tcx>) -> bool {
        match expr.kind {
            E::Index(base, index, _) => {
                self.partial_range(index) || self.contains_partial_slice(base)
            }
            E::DropTemps(base)
            | E::Use(base, _)
            | E::AddrOf(_, _, base)
            | E::Unary(UnOp::Deref, base)
            | E::Field(base, _) => self.contains_partial_slice(base),
            _ => false,
        }
    }

    fn slice_bound(&mut self, bound: &'tcx Expr<'tcx>) -> Code {
        let value = self.expr(bound)?;
        if matches!(bound.kind, E::Lit(_) | E::Path(_)) {
            return Ok(value);
        }
        // Blood needs an explicit type for literals inside a bound's block.
        // Keep the binding inside the index so the base is evaluated first.
        let name = self.unique_local(format!("baBound{}", bound.hir_id.local_id.as_u32()));
        Ok(block(&[format!("let {name}: u64 = {value}"), name]))
    }

    // A partial slice of immutable inert records is exact when a call or
    // method consumes it directly and returns owned data. Do not store,
    // return, capture or rebind the view itself, and do not let a borrowed
    // iterator or slice escape through the result: Blood does not carry the
    // Rust lifetime of a non-Copy view.
    fn borrowed_ty(&self, ty: Ty<'tcx>) -> bool {
        ty.walk().any(|arg| {
            arg.as_region().is_some() || arg.as_type().is_some_and(|part| part.is_ref())
        })
    }

    fn owns_call_result(&self, expr: &Expr<'tcx>) -> bool {
        !self.borrowed_ty(self.check.expr_ty(expr))
    }

    fn borrowed_other_input(&self, child: hir::HirId, inputs: &[&Expr<'tcx>]) -> bool {
        inputs.iter().any(|input| {
            input.hir_id != child && self.borrowed_ty(self.check.expr_ty(input))
        })
    }

    fn ephemeral_partial_slice(&self, index: &'tcx Expr<'tcx>) -> bool {
        let Some((_, hir::Node::Expr(indexing))) = self.tcx.hir_parent_iter(index.hir_id).next()
        else {
            return false;
        };
        if !matches!(indexing.kind, E::Index(_, i, _) if i.hir_id == index.hir_id) {
            return false;
        }
        let mut child = indexing.hir_id;
        for (_, node) in self.tcx.hir_parent_iter(child) {
            let hir::Node::Expr(parent) = node else {
                return false;
            };
            match parent.kind {
                E::AddrOf(_, hir::Mutability::Not, inner)
                | E::Use(inner, _)
                | E::DropTemps(inner)
                    if inner.hir_id == child =>
                {
                    child = parent.hir_id;
                }
                E::Call(_, args) if args.iter().any(|arg| arg.hir_id == child) => {
                    let inputs = args.iter().collect::<Vec<_>>();
                    return self.owns_call_result(parent)
                        && !self.borrowed_other_input(child, &inputs);
                }
                E::MethodCall(_, receiver, args, _)
                    if receiver.hir_id == child
                        || args.iter().any(|arg| arg.hir_id == child) =>
                {
                    let mut inputs = vec![receiver];
                    inputs.extend(args);
                    return self.owns_call_result(parent)
                        && !self.borrowed_other_input(child, &inputs);
                }
                _ => return false,
            }
        }
        false
    }

    fn partial_slice(&mut self, base: &'tcx Expr<'tcx>, index: &'tcx Expr<'tcx>) -> Code {
        let ty = self.check.expr_ty(base).peel_refs();
        let text = ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String));
        let direct_element = match self.check.expr_ty(base).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => Some(*element),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                Some(args.type_at(0))
            }
            ty::Adt(def, args) if def.is_box() && self.program.types.global_allocator(args)
                && let ty::Slice(element) = args.type_at(0).kind() => Some(*element),
            _ if text => Some(self.tcx.types.u8),
            _ => None,
        };
        // Indexing a bounded parameter through `Deref<Target = [T]>` reads
        // the witness view. While that shared borrow is live Rust excludes
        // mutation of the owner, so reading the returned slice is exact.
        let (element, source) = if let Some(element) = direct_element {
            (element, self.slice_operand(base)?)
        } else if matches!(ty.kind(), ty::Param(_))
            && let ty::Slice(element) = self.check.expr_ty_adjusted(base).peel_refs().kind()
            && let Some(witness) = self.param_deref_witness(base, base)?
        {
            if self.program.functions[&self.key].mutable_view_output {
                return Err("mutable slice requires mutable deref".into());
            }
            (*element, witness)
        } else {
            return Err("unsupported slice base".into());
        };
        // A shared subslice of a projected AsRef view keeps the same
        // lender. Taking a range does not copy any of the payloads.
        if self.option_slice_types(base, hir::Mutability::Not).is_none()
            && !element.is_primitive()
            && !matches!(element.kind(), ty::Param(_) | ty::Alias(..))
            && !self.program.types.is_copy(element)
            && !(self.program.types.slice_snapshot_element(element)
                && self.ephemeral_partial_slice(index))
        {
            return Err("non-Copy slice element".into());
        }
        self.slice_range_expr(base, index, source)
    }

    fn slice_range_expr(
        &mut self,
        base: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
        source: String,
    ) -> Code {
        if self.program.types.usize_range_inclusive(self.check.expr_ty(index)) {
            // A plain owner can be read after evaluating the bounds, keeping
            // the view tied to its lender. Never repeat a Deref witness call.
            if !matches!(base.kind, E::Path(_))
                || matches!(self.check.expr_ty(base).peel_refs().kind(), ty::Param(_))
            {
                return Err("inclusive slice base".into());
            }
            let mut lines = Vec::new();
            let (start, end, valid) = self.slice_bounds(&source, index, &mut lines)?;
            lines.push(format!("assert {valid}"));
            lines.push(format!("{source}[{start}..{end}]"));
            return Ok(block(&lines));
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = index.kind else {
            let adjusted_base = self.check.expr_ty_adjusted(base);
            let view_base = crate::types::shared_slice(self.check.expr_ty(base))
                || matches!(adjusted_base.peel_refs().kind(), ty::Slice(_));
            if view_base && self.program.types.integer_range(self.check.expr_ty(index)) {
                let n = index.hir_id.local_id.as_u32();
                let source_name = self.unique_local(format!("baSlice{n}"));
                let bounds = self.unique_local(format!("baBounds{n}"));
                let adjusted = self.check.expr_ty_adjusted(base);
                let source_ty = if matches!(adjusted.peel_refs().kind(), ty::Slice(_)) {
                    self.ty(adjusted)?
                } else {
                    self.ty(self.check.expr_ty(base))?
                };
                // Evaluate the base before the range, and the range just
                // once even when a callback computes both endpoints. The
                // operand may already be a Deref witness view.
                return Ok(block(&[
                    format!("let {source_name}: {source_ty} = {source}"),
                    format!("let {bounds}: (u64, u64) = {}", self.expr(index)?),
                    format!("assert {bounds}.0 <= {bounds}.1 && {bounds}.1 <= {source_name}.len()"),
                    format!("{source_name}[{bounds}.0..{bounds}.1]"),
                ]));
            }
            return Err("stored slice range".into());
        };
        let (start, end) = match fields {
            [] if self.range_full(index) => (String::new(), String::new()),
            [field] if field.ident.name.as_str() == "start" => {
                (self.slice_bound(field.expr)?, String::new())
            }
            [field] if field.ident.name.as_str() == "end" => {
                let end = self.slice_bound(field.expr)?;
                let end = if self.tcx.is_lang_item(
                    self.check.expr_ty(index).ty_adt_def().unwrap().did(),
                    crate::LangItem::RangeToInclusive,
                ) {
                    format!("({end}) + 1u64")
                } else {
                    end
                };
                (String::new(), end)
            }
            [first, last] if first.ident.name.as_str() == "start" => {
                (self.slice_bound(first.expr)?, self.slice_bound(last.expr)?)
            }
            [first, last] if matches!(base.kind, E::Path(_)) => {
                // Range { end, start } evaluates end first. Only a plain
                // base can be delayed until after the endpoint expression.
                let name = self.unique_local(format!("baEnd{}", index.hir_id.local_id.as_u32()));
                let end = self.expr(first.expr)?;
                let start = self.slice_bound(last.expr)?;
                return Ok(block(&[
                    format!("let {name}: u64 = {end}"),
                    format!("{source}[{start}..{name}]"),
                ]));
            }
            _ => return Err("computed reversed slice base".into()),
        };
        Ok(format!("{source}[{start}..{end}]"))
    }

    fn overloaded_slice_witness(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        if self.suppress_deref_adjust_error
            || !self.check.expr_ty_adjusted(e).peel_refs().is_slice()
            || !self.check.expr_adjustments(e).iter().any(|adjustment| {
                matches!(
                    adjustment.kind,
                    Adjust::Deref(DerefAdjustKind::Overloaded(ref overloaded))
                        if overloaded.mutbl == hir::Mutability::Not
                )
            })
        {
            return Ok(None);
        }
        let receiver = if let E::AddrOf(_, hir::Mutability::Not, inner) = e.kind {
            inner
        } else {
            e
        };
        self.param_deref_witness_inner(e, receiver)
    }

    pub fn expr(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        if let Some(alias) = self.format_adapters.uses.get(&e.hir_id) { return Ok(alias.clone()); }
        let function = &self.program.functions[&self.key];
        if let Some((_, index, site, _)) = function.slice_variant && site == e.hir_id {
            return Ok(function.params[index].0.clone());
        }
        if function.slice_reader.is_some() && let Some(call) = self.slice_reader_call(e) {
            return call;
        }
        if let Some(plan) = &function.optional_reader
            && let Some(code) = self.optional_reader_expr(plan, e)
        {
            return code;
        }
        if let Some(writer) = &function.staged_writer
            && let Some(code) = self.writer_expr(writer, e)
        {
            return code;
        }
        if let Some(reader) = &function.staged_reader
            && let Some(code) = self.reader_expr(reader, e)
        {
            return code;
        }
        if function.buffer.as_ref().is_some_and(|buffer| buffer.alternate == e.hir_id) {
            return Ok(function.params[2].0.clone());
        }
        if let Some(&(width, reverse)) = function.chunk_builders.get(&e.hir_id) {
            let input = function.shared_view_input.ok_or("chunk lender")?;
            let data = &function.params[input].0;
            let name = self.unique_local(format!("baChunkWidth{}", e.hir_id.local_id.as_u32()));
            let output = &function.output;
            return Ok(block(&[
                format!("let {name}: u64 = {}", self.expr(width)?),
                format!("assert {name} != 0"),
                format!("{output} {{ data: {data}, width: {name}, taken: 0, reverse: {reverse} }}"),
            ]));
        }
        if function.split_loan.is_some() && let Some(code) = self.split_literal(e) {
            return code;
        }
        if function.split_loan.as_ref().is_some_and(|plan| plan.returned(e.hir_id))
            && let E::Tup([_, shared]) = e.kind
        {
            return self.expr(shared);
        }
        if function.loan_pair == Some(e.hir_id)
            && let E::Tup([value, _]) = e.kind
        {
            return self.value(value);
        }
        if function.output_constructor == Some(e.hir_id) && function.output == "()" {
            return Ok("()".into());
        }
        // A recursive link vector stores opaque words. A raw link must
        // never cross the expression boundary, including an implicit
        // coercion from &mut Node. Vec::resize proves its own null fill.
        if self.program.types.recursive_link(self.check.expr_ty(e))
            || self.program.types.recursive_link(self.check.expr_ty_adjusted(e))
        {
            return Err("raw recursive link".into());
        }
        if let E::Call(fun, _) = e.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.program.functions.get(&Key::original(id)).is_some_and(|function| function.returned_closure)
        {
            return Err("returned closure outside a callback argument".into());
        }
        let function = &self.program.functions[&self.key];
        if let Some(view) = &function.field_slice && view.strided() {
            if view.strided_constructor(e.hir_id) {
                return self.strided_slices(e, view.element);
            }
            if let Some(path) = view.strided_projection(e.hir_id) {
                return Ok(format!("{}.{}", function.params[0].0, path.join(".")));
            }
            if crate::program::loan_option_none(self.tcx, self.check.raw, e)
                && self.check.expr_ty(e) == self.check.expr_ty(self.tcx.hir_body_owned_by(self.id.expect_local()).value)
            {
                return Ok(format!("{}.None", function.output));
            }
        }
        if self.program.functions[&self.key].field_slice.as_ref()
            .is_some_and(|view| view.element_range() && view.borrow == e.hir_id)
            && let E::AddrOf(_, _, place) = e.kind
            && let E::Index(field, index, _) = place.kind
        {
            let data = self.expr(field)?;
            let at = self.unique_local(format!("baElement{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[
                format!("let {at}: u64 = {}", self.expr(index)?),
                format!("assert {at} < {data}.len()"),
                format!("{data}[{at}..{at} + 1u64]"),
            ]));
        }
        if self.program.types.format_arguments(self.check.expr_ty(e))
            && !self.expr_substitutions.contains_key(&e.hir_id)
            && let Some((tokens, ctors, _)) = self.fmt_parse_write(e)
            && ctors.is_empty()
            && tokens.iter().all(|token| matches!(token, FmtToken::Lit(_)))
        {
            let text = tokens
                .iter()
                .map(|token| match token {
                    FmtToken::Lit(text) => text.as_str(),
                    FmtToken::Hole { .. } => unreachable!(),
                })
                .collect::<String>();
            let text = format!("\"{}\"", Self::fmt_escape(&text));
            return Ok(block(&[format!(
                "BaFmtArguments {{ text: {text}, literal: Option<str>.Some({text}) }}"
            )]));
        }
        if let Some(loan) = &self.program.functions[&self.key].nested_loan
            && loan.site == e.hir_id
        {
            return loan
                .value(&self.program.types, &self.bindings)
                .ok_or_else(|| "unproven nested reborrow".into());
        }
        // A materialized receiver must also be reused when an inlined
        // method falls back to ordinary expression lowering.
        if let Some(code) = self.temporary_loan_roots.get(&e.hir_id)
            .or_else(|| self.expr_substitutions.get(&e.hir_id))
        {
            return Ok(code.clone());
        }
        if let E::Unary(UnOp::Deref, unwrap) = e.kind
            && let E::MethodCall(_, next, [], _) = unwrap.kind
            && self.check.type_dependent_def_id(unwrap.hir_id).is_some_and(|id| self.is_option_unwrap(id))
            && let E::MethodCall(_, iter, [], _) = next.kind
            && self.iterator_method(next, "next")
            && let E::MethodCall(_, set, [], _) = iter.kind
            && self.inherent_std_call(iter, "iter")
            && let Some(order) = self.set_order(set)?
        {
            // The key is copied immediately. Indexing the empty snapshot
            // traps on precisely the empty-set branch of unwrap().
            return Ok(format!("{order}[0u64]"));
        }
        if let E::MethodCall(_, row, [key], _) = e.kind
            && self.visit_reads.contains(&row.hir_id)
            && self.inherent_std_call(e, "remove")
        {
            return self.remove_visit_key(row, key);
        }
        if self.visit_reads.contains(&e.hir_id)
            && let E::Index(rows, index, _) = e.kind
        {
            return Ok(format!("{}[{}].order", self.expr(rows)?, self.expr(index)?));
        }
        if let Some(step) = self.indexed_steps.get(&e.hir_id).cloned() {
            return self.indexed_map_step(step);
        }
        if let Some(step) = self.tree_steps.get(&e.hir_id).cloned() {
            return self.tree_cursor_step(e.hir_id, step);
        }
        if let Some(step) = self.map_steps.get(&e.hir_id).cloned() {
            return self.map_step(step);
        }
        if !self.program.types.owned_chains.is_empty() && let Some(code) = self.chain_expr(e) {
            return code;
        }
        if let Some(code) = self.branch_choice_presence(e) {
            return code;
        }
        if let Some(code) = self.branch_choice_take_unwrap(e) {
            return code;
        }
        if let Some(code) = self.branch_choice_take(e) {
            return code;
        }
        if self.return_arms.remove(&e.hir_id) {
            return self.return_value(e);
        }
        if let Some(place) = self.loan_receivers.get(&e.hir_id) {
            return Ok(place.clone());
        }
        // A transparent loan wrapper field access is the borrow itself: the
        // struct only exists in Rust to move the loan onward.
        if let E::Field(base, _) = e.kind
            && crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(base).peel_refs()).is_some()
        {
            // An overloaded dereference can select a field on a different
            // object. Only the wrapper's own field is the loan itself.
            if self.check.expr_adjustments(base).iter().any(|adj| {
                matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
            }) {
                return Err("overloaded loan wrapper field".into());
            }
            return self.expr(base);
        }
        if let E::Path(ref path) = e.kind
            && let Res::Local(id) = self.check.qpath_res(path, e.hir_id)
            && let Some(place) = self.wrapper_aliases.get(&id)
        {
            if !self.loan_wrapper_use_allowed(e.hir_id) {
                return Err("stored loan wrapper".into());
            }
            let place = place.clone();
            return Ok(place);
        }
        // Parameters and `self` carry the same loan as an alias does.
        if let E::Path(ref path) = e.kind
            && matches!(self.check.qpath_res(path, e.hir_id), Res::Local(_))
            && crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(e).peel_refs()).is_some()
            && !self.loan_wrapper_use_allowed(e.hir_id)
        {
            return Err("stored loan wrapper".into());
        }
        if let E::Unary(UnOp::Deref, cast) = e.kind
            && let Some(value) = self.transparent_slice_value(cast)?
        {
            return Ok(value);
        }
        // Tuple struct constructor syntax for a transparent loan wrapper is
        // the same construction as the braced literal: pass the single
        // argument onward, but only into a loan position.
        if let E::Call(fun, [arg]) = e.kind
            && let E::Path(ref path) = fun.kind
            && let Res::Def(hir::def::DefKind::Ctor(..), _ctor) = self.check.qpath_res(path, fun.hir_id)
        {
            if crate::types::loan_wrapper_inner(self.tcx, self.check.expr_ty(e)).is_some() {
                if !self.loan_wrapper_position_allowed(e.hir_id) {
                    return Err("stored loan wrapper".into());
                }
                return self.expr(arg);
            }
        }
        let erased_path = self.erased_box_local(e);
        let box_copy = !erased_path && !self.suppress_box_copy && self.box_copy_adjustment(e);
        if box_copy
            && matches!(
                self.check.expr_ty_adjusted(e).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Err("mutable Box dereference".into());
        }
        if let E::AddrOf(_, hir::Mutability::Mut, place) = e.kind
            && self.box_write_place(place)
        {
            return Err("mutable Box dereference".into());
        }
        if let Some(witness) = self.overloaded_slice_witness(e)? {
            return Ok(witness);
        }
        if let Some(code) = self.overloaded_text_deref(e)? {
            return Ok(code);
        }
        let code = if self.fallible(self.check.expr_ty(e)) && !self.raw_results.remove(&e.hir_id) {
            self.result_expr(e)?
        } else {
            self.expr_unadjusted(e)?
        };
        if box_copy {
            return Ok(format!("({code}).get()"));
        }
        // A PathBuf deref-coercion borrows its unchanged platform bytes.
        // Only a shared Path can use the driver's immutable snapshot model.
        let source = self.check.expr_ty(e).peel_refs();
        if let ty::Ref(_, target, mutability) = self.check.expr_ty_adjusted(e).kind()
            && source != *target
            && !source.is_never()
            && let Some(path) = target.ty_adt_def()
            && crate::types::is_std_path(self.tcx, path.did())
        {
            if !source
                .ty_adt_def()
                .is_some_and(|buf| crate::types::is_std_path_buf(self.tcx, buf.did()))
            {
                return Err("custom Path coercion".into());
            }
            if *mutability == hir::Mutability::Mut {
                return Err("mutable PathBuf dereference".into());
            }
            let name = self.ty(*target)?;
            return Ok(format!("{name} {{ encoded: ({code}).encoded.clone() }}"));
        }
        // Auto-deref through a Cow reads its payload.
        let read = if crate::types::cow_str(self.tcx, source) {
            "baCowStrRead"
        } else if crate::types::cow_byte_slice(self.tcx, source) {
            "baCowBytesRead"
        } else {
            return Ok(code);
        };
        let through = self.check.expr_adjustments(e).iter().any(|adjustment| {
            matches!(
                adjustment.kind,
                Adjust::Deref(DerefAdjustKind::Overloaded(_))
            )
        });
        Ok(if through && crate::types::cow_byte_slice(self.tcx, source)
            && self.program.functions[&self.key].shared_view_input.is_some()
            && self.local_field_place(e.peel_borrows())
        {
            // Both variants store bytes in the owner's vector. Borrow
            // directly instead of taking a slice of a temporary clone.
            format!("match {code} {{ .Borrowed {{ field0: xs }} => xs[..], .Owned {{ field0: ys }} => ys[..] }}")
        } else if through {
            format!("{read}(({code}).clone())")
        } else {
            code
        })
    }

    // Formatter results have their own lowering.
    fn fallible(&self, ty: Ty<'tcx>) -> bool {
        result_parts(self.tcx, ty).is_some_and(|(_, error)| {
            !matches!(error.kind(), ty::Adt(def, _)
                if matches!(self.tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error"))
        })
    }

    pub(super) fn raw_result(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        self.raw_results.insert(e.hir_id);
        let code = self.expr(e);
        self.raw_results.remove(&e.hir_id);
        code
    }

    // A move from a directly bound Vec transfers the allocation to either
    // variant, including spare capacity when the error uses a fails channel.
    fn moves_local_vec(&self, arg: &Expr<'tcx>) -> bool {
        self.primitive_vec(self.check.expr_ty(arg))
            && self.check.expr_adjustments(arg).is_empty()
            && self.expr_local(arg).is_some_and(|binding| {
                matches!(self.tcx.parent_hir_node(binding), hir::Node::LetStmt(local)
                    if local.pat.hir_id == binding)
            })
    }

    fn result_expr(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        let exit = self.result_exits.contains(&e.hir_id) && !function.error_value;
        if exit && function.state_output && matches!(e.kind, E::Call(..) | E::MethodCall(..)) {
            return self.state_result(e);
        }
        let wrapper = function.error.clone().filter(|_| exit);
        match e.kind {
            E::Call(fun, [arg])
                if matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                    if matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..))) =>
            {
                if wrapper.is_some() {
                    return self.expr_unadjusted(e);
                }
                let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
                    return Err("Result constructor".into());
                };
                let ok = self
                    .tcx
                    .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultOk);
                let arg_ty = self.check.expr_ty(arg);
                let mut value = if wide_int(arg_ty) {
                    self.wide_value(arg)?
                } else {
                    self.expr(arg)?
                };
                if let Some(view) = &function.field_slice && view.fallible()
                    && (view.nested_holder(arg.hir_id) || (!ok && self.result_exits.contains(&e.hir_id)))
                {
                    return Ok(format!("{}.{}({value})", function.output, if ok { "Ok" } else { "Err" }));
                }
                if crate::types::shared_str(arg_ty)
                    || self.program.types.text_snapshot(arg_ty)
                    || (!self.moves_local_vec(arg) && !arg_ty.has_param() && !self.program.types.is_copy(arg_ty))
                {
                    value = format!("({value}).clone()");
                }
                let result = self.constructor_name(e)?;
                Ok(format!("{result}.{}({value})", if ok { "Ok" } else { "Err" }))
            }
            E::Call(..) | E::MethodCall(..) => {
                let start = self.calls.len();
                if wrapper.is_none() {
                    return self.capture_result(e);
                }
                let code = self.expr_unadjusted(e)?;
                let value = self.std_results.contains(&e.hir_id)
                    || self.calls[start..]
                        .last()
                        .is_some_and(|call| self.program.functions[&call.target].error_value)
                        && self.expr_is_value_result(e);
                match wrapper {
                    Some(wrapper) if value => Ok(self.raise_stored(code, &wrapper)),
                    _ => Ok(code),
                }
            }
            // The question mark of a nested Result leaves the inner one as data.
            E::Path(_) | E::Field(..) | E::Index(..) | E::Unary(UnOp::Deref, _)
            | E::Match(_, _, MatchSource::TryDesugar(_)) => {
                let code = self.expr_unadjusted(e)?;
                Ok(match wrapper {
                    Some(wrapper) if !code.starts_with("fail ") => self.raise_stored(code, &wrapper),
                    _ => code,
                })
            }
            _ => self.expr_unadjusted(e),
        }
    }

    fn raise_stored(&mut self, stored: String, wrapper: &str) -> String {
        let subject = self.unique_local("baRet".into());
        let payload = self.unique_local("baRetOk".into());
        let failed = self.unique_local("baRetErr".into());
        block(&[
            format!("let {subject} = {stored}"),
            format!(
                "match {subject} {{ .Ok({payload}) => {payload}, .Err({failed}) => fail {wrapper} {{ value: {failed} }} }}"
            ),
        ])
    }

    fn expr_unadjusted(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        if let Some(binding) = self.program.types.rc_projection(self.check.raw, e) {
            return self.expr(binding);
        }
        let ty = self.check.expr_ty(e);
        if ty.is_box() && self.check.expr_ty_adjusted(e).is_box() {
            let adjusted = self.check.expr_ty_adjusted(e);
            if let Some(item) = self.program.types.boxed_integer_iterator(adjusted) {
                if ty != adjusted {
                    return self.boxed_range(e, item);
                }
                if !matches!(e.kind, E::Block(..) | E::If(..) | E::Match(..))
                    && !matches!(e.kind, E::Call(fun, _)
                        if matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _) if id.is_local()))
                {
                    return Err("unproven boxed iterator".into());
                }
            } else {
                self.ty(adjusted)?;
            }
        }
        if wide_int(ty)
            && !matches!(
                e.kind,
                E::Block(..)
                    | E::If(..)
                    | E::Match(..)
                    | E::Index(..)
                    | E::Path(..)
                    | E::Lit(..)
                    | E::Cast(..)
                    | E::Unary(UnOp::Deref | UnOp::Neg, ..)
                    | E::DropTemps(..)
                    | E::AddrOf(..)
                    | E::Use(..)
            )
            && e.hir_id
                != self
                    .tcx
                    .hir_body_owned_by(self.id.expect_local())
                    .value
                    .hir_id
        {
            return Err(format!("unsupported width {ty} in expression"));
        }
        if crate::types::shared_str(self.check.expr_ty_adjusted(e))
            && !ty.is_never()
            && !ty.peel_refs().is_str()
            && !self.program.types.rc_leaf_adjustment(ty, self.check.expr_ty_adjusted(e))
            && !crate::types::cow_str(self.tcx, ty.peel_refs())
            && !ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            && !matches!(ty.peel_refs().kind(), ty::Adt(def, box_args)
                if def.is_box()
                    && self.program.types.global_allocator(box_args)
                    && box_args.type_at(0).is_str())
            && !self.program.types.shared_text(ty.peel_refs())
        {
            return Err("custom string coercion".into());
        }
        // The adjusted type can hide a user-defined Deref that selects a
        // different slice. Blood accepts Vec directly as a slice view.
        if self.check.expr_ty_adjusted(e).peel_refs().is_slice()
            && !self.suppress_deref_adjust_error
            && self.check.expr_adjustments(e).iter().any(|adjustment| {
                matches!(
                    adjustment.kind,
                    Adjust::Deref(DerefAdjustKind::Overloaded(_))
                )
            })
            && !ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
            && !crate::types::cow_byte_slice(self.tcx, ty.peel_refs())
            && !self.program.types.shared_handle_slice(ty.peel_refs())
            && !self.boxed_vec_join_receiver(e)
        {
            return Err("overloaded slice dereference".into());
        }
        if let Some((table, index)) =
            crate::program::unsafe_utf8::unchecked_range(self.tcx, self.check.raw, e)
        {
            let source = self.expr(table)?;
            return self.slice_range_expr(table, index, source);
        }
        if let Some((table, index)) = self.unchecked_slice_method(e, false)
            && let ty::Ref(_, element, hir::Mutability::Not) = self.check.expr_ty(e).kind()
            && self.program.types.is_copy(*element)
            && self.plain_copy_data(*element)
            && !self.program.types.borrowed(*element)
        {
            let source = self.expr(table)?;
            let index = self.slice_bound(index)?;
            return Ok(format!("({source})[{index}]"));
        }
        if let Some((table, index)) = self.checked_slice_read(e) {
            let source = match self.static_table_field(table) {
                Some(data) => data,
                None => self.expr(table)?,
            };
            let index = self.slice_bound(index)?;
            let ty = self.check.expr_ty(table);
            if ty.is_array() && !matches!(table.kind, E::Path(_)) {
                // A computed array needs an element type even inside a block.
                let name = self.unique_local(format!("baTable{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("let {name}: {} = {source}", self.ty(ty)?),
                    format!("{name}[{index}]"),
                ]));
            }
            return Ok(format!("({source})[{index}]"));
        }
        if let Some(code) = self.byte_memory_call(e)? {
            return Ok(code);
        }
        if let Some(code) = self.byte_read(e)? {
            return Ok(code);
        }
        match e.kind {
            E::Block(b, None) => match self.spare_byte_block(b)? {
                Some(code) => Ok(code),
                None => self.statements(b),
            },
            E::Lit(ref lit) if ty.is_floating_point() => {
                Ok(format!("{}{}", literal(lit)?, self.ty(ty)?))
            }
            E::Lit(ref lit) if wide_int(ty) => self.wide_value(e),
            E::Lit(ref lit) => {
                let code = literal(lit)?;
                // Byte strings are &'static [u8; N] in Rust. Where typeck
                // records a pointer coercion (the unsize to &[u8] Rust also
                // propagates into if/match branches), annotate the slice
                // type once so length-indexed arrays cannot mismatch.
                if matches!(lit.node, LitKind::ByteStr(..))
                    && self
                        .check
                        .expr_adjustments(e)
                        .iter()
                        .any(|adjustment| matches!(adjustment.kind, Adjust::Pointer(_)))
                {
                    Ok(format!("{{ let baByteStr: [u8] = {code}; baByteStr }}"))
                } else {
                    Ok(code)
                }
            }
            E::Path(ref path) => self.path(e, path),
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place)
                if let Some(value) = self.static_unit_object(e, place)? =>
            {
                Ok(value)
            }
            E::DropTemps(x) | E::AddrOf(_, _, x) | E::Use(x, _)
                if wide_int(self.check.expr_ty(x)) =>
            {
                self.wide_value(x)
            }
            E::DropTemps(x) | E::AddrOf(_, _, x) | E::Use(x, _) => self.expr(x),
            E::Unary(UnOp::Deref, x) if self.mutable_array_chunk_local(x).is_some() => {
                let view = self.mutable_array_chunk_local(x).unwrap();
                Ok(self.mutable_array_chunk_value(&view))
            }
            E::Unary(UnOp::Deref, x) if self.mutable_unit_source(x).is_some() => {
                Ok(format!("({})[0]", self.expr(x)?))
            }
            E::Unary(UnOp::Deref, x) if self.check.expr_ty(x).is_ref() => self.expr(x),
            E::Unary(UnOp::Deref, x) if self.check.expr_ty(x).is_box() => {
                let boxed = self.check.expr_ty(x);
                self.ty(boxed)?;
                let value = self.expr(x)?;
                if self.program.types.boxed_value(boxed).is_some() {
                    Ok(format!("({value}).get()"))
                } else {
                    Ok(value)
                }
            }
            E::Unary(UnOp::Deref, x)
                if crate::types::cow_str(self.tcx, self.check.expr_ty(x).peel_refs()) =>
            {
                let value = self.expr(x)?;
                Ok(format!("baCowStrRead(({value}).clone())"))
            }
            E::Unary(UnOp::Deref, x)
                if crate::types::cow_byte_slice(self.tcx, self.check.expr_ty(x).peel_refs()) =>
            {
                let value = self.expr(x)?;
                Ok(format!("baCowBytesRead(({value}).clone())"))
            }
            E::Unary(UnOp::Deref, x)
                if self.check.expr_ty(e).is_str()
                    && self
                        .check
                        .expr_ty(x)
                        .peel_refs()
                        .ty_adt_def()
                        .is_some_and(|def| {
                            self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                        }) =>
            {
                // String's standard Deref exposes exactly its contiguous UTF-8
                // text. Blood uses that representation for String already, so
                // the place dereference is an identity on the erased value.
                self.expr(x)
            }
            E::Unary(UnOp::Deref, x)
                if let Some(field) = self.deref_vec_field(self.check.expr_ty(x).peel_refs(), false) =>
            {
                // The MIR proof accepts only a Deref implementation that
                // borrows one whole Vec field. The overloaded operation is
                // therefore exactly that field selection, not user behavior.
                Ok(format!("{}.{}", self.expr(x)?, field))
            }
            E::Unary(UnOp::Deref, _) => Err("overloaded dereference".into()),
            E::Unary(UnOp::Neg, _) if wide_int(ty) => self.wide_value(e),
            E::Unary(op, x) => {
                if let Some(id) = self.check.type_dependent_def_id(e.hir_id) {
                    let receiver = self.check.expr_ty(x);
                    if let Some(owner) = self.bound_trait(id, receiver) {
                        return self.call_operation(e, owner, id, &[x], false);
                    }
                    if let Some(owner) = self.tcx.trait_of_assoc(id)
                        && self.projected_receiver(receiver)
                    {
                        return self.call_operation(e, owner, id, &[x], false);
                    }
                    if !receiver.peel_refs().is_primitive() {
                        let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
                        if !target.is_local() {
                            return Err("overloaded unary operation".into());
                        }
                        // Type parameters can require trait witnesses that the
                        // operator caller does not propagate. Const arguments
                        // use the ordinary call substitutions.
                        let implementation = self.tcx.generics_of(self.tcx.parent(target));
                        if implementation.own_params.iter().any(|param| {
                            matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                        }) {
                            // Inside an impl, rustc's substitution is already
                            // expressed in the caller's impl parameters, so
                            // the callee's trait requirements stay in the
                            // same witness namespace. A free generic caller
                            // would need a separate operator witness that the
                            // unary ABI does not carry yet.
                            if self.tcx.impl_of_assoc(self.id).is_none()
                                || !types.types().all(|part| matches!(part.kind(), ty::Param(_)))
                            {
                                return Err("generic unary operation".into());
                            }
                        }
                        return self.invoke(self.call_key(target, types)?, &[x], None);
                    }
                }
                let op = if op == UnOp::Not && ty.is_integral() {
                    "~"
                } else {
                    op.as_str()
                };
                Ok(format!("({op}{})", self.expr(x)?))
            }
            E::Binary(op, x, y) => {
                let left = self.check.expr_ty(x);
                if let Some(code) = self.ndarray_binary(e, op.node, x, y)? {
                    return Ok(code);
                }
                if let Some(code) = self.num_bigint_binary(e, op.node.as_str(), x, y)? {
                    return Ok(code);
                }
                if let Some(code) = self.cross_projection_equality(e, op.node.as_str(), x, y)? {
                    return Ok(code);
                }
                if op.node == hir::BinOpKind::Div
                    && left == ty
                    && left == self.check.expr_ty(y)
                    && let Some(value) = self.literal_float_division(ty, x, y)
                {
                    return Ok(value);
                }
                // BaIoErrorKind derives Eq in Blood, so kind equality is the
                // native comparison — no discriminant lowering needed.
                if matches!(op.node.as_str(), "==" | "!=")
                    && left == self.check.expr_ty(y)
                    && left
                        .ty_adt_def()
                        .is_some_and(|def| crate::types::is_io_error_kind(self.tcx, def.did()))
                {
                    let lhs = self.expr(x)?;
                    let rhs = self.expr(y)?;
                    return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                }
                // Fieldless enums compare through their discriminant values,
                // which is exactly what Rust's derived PartialOrd/PartialEq
                // do, explicit discriminants included. A handwritten
                // PartialOrd can order them differently.
                if op.node.is_comparison()
                    && left == self.check.expr_ty(y)
                    && let Some(def) = left.ty_adt_def()
                    && def.is_enum()
                    && def.all_fields().next().is_none()
                    && !wide_int(def.repr().discr_type().to_ty(self.tcx))
                    && left.is_structural_eq_shallow(self.tcx)
                    && (matches!(op.node.as_str(), "==" | "!=")
                        || self.derived_partial_ord(e.hir_id, left))
                {
                    let discr = def.repr().discr_type().to_ty(self.tcx);
                    let lhs = self.enum_cast(x, discr)?;
                    let rhs = self.enum_cast(y, discr)?;
                    return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                }
                // A comparison of primitive wide integers is always the
                // builtin limb ordering: primitive types cannot carry a user
                // Ord implementation, even when the operator was written
                // through a generic trait bound and type dependence is still
                // recorded at this node.
                if wide_int(left)
                    && op.node.is_comparison()
                    && left == self.check.expr_ty(y)
                {
                    return self.wide_compare(x, y, op.node.as_str());
                }
                let ordered = op.node.is_comparison()
                    && left == self.check.expr_ty(y)
                    && matches!(left.peel_refs().kind(), ty::Param(p)
                        if self.program.functions[&self.key].ordered.contains(&p.index));
                // Shared references compare their referents. In particular,
                // slice.get(i) and Some(&x) each lower to an Option of values.
                let equality =
                    matches!(op.node.as_str(), "==" | "!=") && left == self.check.expr_ty(y);
                // Option needs typed bindings below so Blood can infer None.
                let comparison = left.peel_refs();
                let optional = comparison
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Option));
                if equality && !optional && self.native_equality(left) {
                    let lhs = self.slice_operand(x)?;
                    let rhs = self.slice_operand(y)?;
                    return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                }
                // A handwritten ne is not necessarily !eq. Dispatch it before
                // structural equality would negate the eq-shaped comparison.
                if equality
                    && op.node.as_str() == "!="
                    && let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                    && let Some((key, negate)) =
                        self.local_equality(id, left, self.check.expr_ty(y), true)
                    && !negate
                {
                    return self.invoke(key, &[x, y], None);
                }
                // Compare both operands exactly once and in source order.
                // Only use structural equality when every field supports it.
                if equality
                    && matches!(
                        comparison.kind(),
                        ty::Adt(..) | ty::Tuple(..) | ty::Array(..) | ty::Slice(..)
                    )
                {
                    let n = e.hir_id.local_id.as_u32();
                    let a = self.unique_local(format!("baEqL{n}"));
                    let b = self.unique_local(format!("baEqR{n}"));
                    // Tuple ne calls ne on each field in order, even when a
                    // custom ne differs from !eq. typed_equality_test yields
                    // !ne for a type parameter. Negating the conjunction below
                    // preserves the standard tuple impl's early exit.
                    let tuple_ne = op.node.as_str() == "!="
                        && crate::program::copy_tuple_ne(self.tcx, self.id, self.check.raw.expr_ty(x));
                    let mut comparison_code = if tuple_ne && let ty::Tuple(fields) = left.kind() {
                        // A callback's consumer can acquire Copy requirements
                        // after its enclosing call has already been lowered.
                        // Retry this form with the conservative Copy signature.
                        if self.in_closure && self.program.functions[&self.key].copy_relaxed {
                            return Err("tuple comparison callback requires Copy".into());
                        }
                        let mut tests = Vec::new();
                        for (index, field) in fields.iter().enumerate() {
                            tests.push(self.typed_equality_test(
                                &[x, y], field, &format!("{a}.{index}"), &format!("{b}.{index}"),
                            )?);
                        }
                        Ok((self.ty(left)?, tests.join(" && ")))
                    } else {
                        self.structural_comparison(&a, comparison, &b)
                    };
                    if comparison_code.is_err() && optional {
                        let l = self.unique_local(format!("baSomeL{n}"));
                        let r = self.unique_local(format!("baSomeR{n}"));
                        if let Some(call) =
                            self.option_payload_equality(e.hir_id, comparison, &[x, y], &l, &r)
                        {
                            let call = call?;
                            let test = format!(
                                "(match ({a}, {b}) {{ (.None, .None) => true, (.Some({l}), .Some({r})) => {call}, _ => false }})"
                            );
                            comparison_code = Ok((self.ty(comparison)?, test));
                        }
                    }
                    if let Ok((tycode, joined)) = comparison_code {
                        let result = if op.node.as_str() == "==" {
                            joined
                        } else {
                            format!("!({joined})")
                        };
                        // For two reads of the same owned place, a second let
                        // can move the value while the first view is still live.
                        // Snapshot the first read, preserving NaN comparisons.
                        let mut lhs = self.expr(x)?;
                        if self
                            .place_root(x)
                            .is_some_and(|root| self.place_root(y) == Some(root))
                            && !comparison.has_non_region_param()
                            && !tycode.starts_with('[')
                        {
                            lhs = format!("({lhs}).clone()");
                        }
                        return Ok(block(&[
                            format!("let {a}: {tycode} = {lhs}"),
                            format!("let {b}: {tycode} = {}", self.expr(y)?),
                            format!("({result})"),
                        ]));
                    }
                }
                if equality
                    && let Some(compared) =
                        self.vec_operator_equality(e.hir_id, x, y, left, op.node.as_str() == "!=")?
                {
                    return Ok(compared);
                }
                let textual = |ty: Ty<'tcx>| {
                    let peeled = ty.peel_refs();
                    peeled.is_str()
                        || crate::types::cow_str(self.tcx, peeled)
                        || peeled.ty_adt_def().is_some_and(|def| {
                            self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                        })
                };
                let both_textual = textual(left) && textual(self.check.expr_ty(y));
                if matches!(op.node.as_str(), "==" | "!=")
                    && (crate::types::cow_str(self.tcx, left.peel_refs())
                        || crate::types::cow_str(self.tcx, self.check.expr_ty(y).peel_refs()))
                    && both_textual
                {
                    // Cow equality in Rust compares contents across variants;
                    // a mixed Cow/str comparison reads the Cow payload.
                    let lhs = self.expr(x)?;
                    let rhs = self.expr(y)?;
                    let l = if crate::types::cow_str(self.tcx, left.peel_refs()) {
                        format!("baCowStrRead(({lhs}).clone())")
                    } else {
                        lhs
                    };
                    let r = if crate::types::cow_str(self.tcx, self.check.expr_ty(y).peel_refs()) {
                        format!("baCowStrRead(({rhs}).clone())")
                    } else {
                        rhs
                    };
                    return Ok(format!("({l} {} {r})", op.node.as_str()));
                }
                if matches!(op.node.as_str(), "==" | "!=")
                    && crate::types::cow_byte_slice(self.tcx, left.peel_refs())
                    && crate::types::cow_byte_slice(self.tcx, self.check.expr_ty(y).peel_refs())
                {
                    let lhs = self.expr(x)?;
                    let rhs = self.expr(y)?;
                    return Ok(format!(
                        "(baCowBytesRead(({lhs}).clone()) {} baCowBytesRead(({rhs}).clone()))",
                        op.node.as_str()
                    ));
                }
                // Slice and array equality in Rust is always a content
                // comparison, regardless of which side is a reference, a
                // slice or an array. Blood == on slice storage compares
                // exactly that, length included, so the operands only need
                // materializing. Scalar elements keep the comparison pure
                // data; NaN compares unequal in both languages.
                let scalar_elements = |ty: Ty<'tcx>| match ty.peel_refs().kind() {
                    ty::Slice(elem) | ty::Array(elem, _) => {
                        elem.is_numeric() && !wide_int(*elem) || elem.is_bool() || elem.is_char()
                    }
                    _ => false,
                };
                if matches!(op.node.as_str(), "==" | "!=")
                    && scalar_elements(left)
                    && scalar_elements(self.check.expr_ty(y))
                {
                    let lhs = self.slice_operand(x)?;
                    let rhs = self.slice_operand(y)?;
                    return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                }
                // A local RHS permits Rust impls even for primitive receivers,
                // e.g. Mul<Vector> for f64. Dispatch to the selected impl.
                let right = self.check.expr_ty(y);
                // Rust also dispatches division by NonZero<T> through a trait.
                // Blood stores the divisor as T, so use ordinary scalar arithmetic.
                let nonzero_divisor = matches!(op.node.as_str(), "/" | "%")
                    && crate::types::nonzero_primitive(self.tcx, right.peel_refs())
                        == Some(left.peel_refs());
                if let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                    && (!left.peel_refs().is_primitive() || right.peel_refs().is_adt())
                    && !nonzero_divisor
                    && !both_textual
                    && !ordered
                {
                    let tuple_left = left.peel_refs();
                    if matches!(op.node.as_str(), "<" | "<=" | ">" | ">=")
                        && tuple_left == right.peel_refs()
                        && matches!(tuple_left.kind(), ty::Tuple(_))
                        && tuple_orderable(tuple_left)
                    {
                        let lhs = self.expr(x)?;
                        let rhs = self.expr(y)?;
                        return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                    }
                    // Both languages compare hash containers by content, not by
                    // insertion order. Nominal values may define their own equality.
                    let container = left.peel_refs();
                    if matches!(op.node.as_str(), "==" | "!=")
                        && container == self.check.expr_ty(y).peel_refs()
                        && self.program.types.comparable_hash_container(container)
                    {
                        let lhs = self.expr(x)?;
                        let rhs = self.expr(y)?;
                        return Ok(format!("{lhs} {} {rhs}", op.node.as_str()));
                    }
                    let std_path = |ty: Ty<'tcx>| ty.ty_adt_def().is_some_and(|def| {
                        crate::types::is_std_path(self.tcx, def.did())
                            || crate::types::is_std_path_buf(self.tcx, def.did())
                    });
                    if matches!(op.node.as_str(), "==" | "!=")
                        && std_path(container)
                        && std_path(self.check.expr_ty(y).peel_refs())
                        && self.tcx.sess.target.options.families.iter().any(|family| family == "unix")
                    {
                        self.helper("baUnixPathCmp");
                        let lhs = self.unique_local(format!("baLeft{}", e.hir_id.local_id.as_u32()));
                        let rhs = self.unique_local(format!("baRight{}", e.hir_id.local_id.as_u32()));
                        let lines = [
                            format!("let {lhs}: {} = ({}).clone()", self.ty(container)?, self.expr(x)?),
                            format!("let {rhs}: {} = ({}).clone()", self.ty(self.check.expr_ty(y).peel_refs())?, self.expr(y)?),
                            format!("baUnixPathCmp({lhs}.encoded[..], {rhs}.encoded[..]) {} 0", op.node.as_str()),
                        ];
                        return Ok(block(&lines));
                    }
                    if let Some(owner) = self.bound_trait(id, left) {
                        return self.call_operation(e, owner, id, &[x, y], false);
                    }
                    if let Some(owner) = self.tcx.trait_of_assoc(id)
                        && self.projected_receiver(left)
                    {
                        return self.call_operation(e, owner, id, &[x, y], false);
                    }
                    let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
                    if !target.is_local() {
                        // Only a trait default delegates to partial_cmp. Invoke
                        // the selected local implementation once, preserving
                        // operand order and treating None as incomparable.
                        if target == id
                            && left == right
                            && left.ty_adt_def().is_some_and(|d| {
                                d.is_enum() && d.all_fields().next().is_none()
                            })
                            && self.program.types.is_copy(left)
                            && matches!(ty::Instance::try_resolve(
                                self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id), id, types
                            ), Ok(Some(default)) if default.def_id() == id)
                            && let Some(cmp) = self.partial_cmp_instance(e.hir_id, left)
                            && cmp.def_id().is_local()
                        {
                            let order = match op.node.as_str() {
                                "<" | "<=" => "Less",
                                ">" | ">=" => "Greater",
                                _ => return Err("unsupported partial order operator".into()),
                            };
                            let equal = if matches!(op.node.as_str(), "<=" | ">=") {
                                ".Some(.Equal) => true, "
                            } else {
                                ""
                            };
                            let key = self.call_key(cmp.def_id(), cmp.args)?;
                            let call = self.invoke(key, &[x, y], None)?;
                            return Ok(format!(
                                "match {call} {{ .Some(.{order}) => true, {equal}_ => false }}"
                            ));
                        }
                        if matches!(op.node.as_str(), "==" | "!=")
                            && let Some((key, negate)) =
                                self.local_equality(id, left, right, op.node.as_str() == "!=")
                        {
                            let call = self.invoke(key, &[x, y], None)?;
                            return Ok(if negate { format!("!({call})") } else { call });
                        }
                        if let Some(code) = self.external_mir_call(target, types, e, &[x, y])? {
                            return Ok(code);
                        }
                        return Err("overloaded binary operation".into());
                    }
                    return self.invoke(self.call_key(target, types)?, &[x, y], None);
                }
                let lhs = self.expr(x)?;
                let rhs = if matches!(op.node.as_str(), "<<" | ">>") {
                    self.shift_count(ty, y)?
                } else {
                    self.expr(y)?
                };
                if op.node.as_str() == "+" && both_textual {
                    return Ok(format!("std.text.concat({lhs}, {rhs})"));
                }
                if ty.is_bool() && matches!(op.node.as_str(), "&" | "|") {
                    // Rust evaluates both operands before applying the operator.
                    let operator = if op.node.as_str() == "&" { "&&" } else { "||" };
                    if self.scalar_atom(x, &lhs, "bool").is_some()
                        && self.scalar_atom(y, &rhs, "bool").is_some()
                    {
                        return Ok(format!("({lhs} {operator} {rhs})"));
                    }
                    let suffix = e.hir_id.local_id.as_u32();
                    let a = self.unique_local(format!("baLeft{suffix}"));
                    let b = self.unique_local(format!("baRight{suffix}"));
                    return Ok(block(&[
                        format!("let {a}: bool = {lhs}"),
                        format!("let {b}: bool = {rhs}"),
                        format!("{a} {operator} {b}"),
                    ]));
                }
                let operator = if op.node.as_str() == "^" && ty.is_bool() {
                    "!="
                } else {
                    op.node.as_str()
                };
                Ok(format!("({lhs} {operator} {rhs})"))
            }
            E::Assign(..) | E::AssignOp(..)
                if let Some(code) = self.prefix_assignment(e).or_else(|| self.narrowed_assignment(e)) =>
            {
                code
            }
            E::Assign(x, y, _) if matches!(x.kind, E::Field(base, name)
                if self.static_slice(base, name.name).is_some()) =>
            {
                self.static_slice_write(x, y)
            }
            E::Assign(x, ..) | E::AssignOp(_, x, _) if self.contains_partial_slice(x) => {
                Err("assignment through partial slice".into())
            }
            // A mutable place has no separate reference slot in Blood.
            // Replacing one through a double reference would overwrite the
            // current referent. Slice views have actual rebindable storage.
            E::Assign(x, ..)
                if matches!(x.kind, E::Unary(UnOp::Deref, _))
                    && matches!(
                        self.check.expr_ty(x).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    )
                    && !crate::types::mutable_view(self.tcx, self.check.expr_ty(x)) =>
            {
                Err("mutable reference slot assignment".into())
            }
            E::Assign(x, y, _) if self.projected_view_target(x).is_some() => {
                let (target, element, owner, method, arg) = self.projected_view_target(x).unwrap();
                let value = self.expr(y)?;
                let mut setup = Vec::new();
                let place = if let Some(view) = self.mutable_subslice_view(arg, &mut setup)? {
                    view
                } else {
                    let place = self.exclusive_place(arg, &mut setup)?.ok_or("projected view place")?;
                    if !setup.is_empty() {
                        return Err("computed projected view place".into());
                    }
                    place
                };
                let suffix = e.hir_id.local_id.as_u32();
                let name = self.unique_local(format!("baViewValue{suffix}"));
                let end = self.unique_local(format!("baViewEnd{suffix}"));
                let witness = self.projected_view_witness(target, element, owner, method);
                let parameter = self.ty(target)?;
                setup.insert(0, format!("let {name}: {parameter} = {value}"));
                setup.extend([
                    format!("let {end}: u64 = {place}.len()"),
                    format!("{witness}.prepare(mut {place}, 0, {end}, Option<{parameter}>.None)"),
                    format!("{witness}.put(mut {place}, 0, {end}, move {name})"),
                ]);
                Ok(block(&setup))
            }
            E::Assign(x, y, _)
                if self.contains_partial_slice(y)
                    && self.place_root(x).is_some()
                    && self.place_root(x) == self.place_root(y)
                    && !(matches!(x.kind, E::Path(_))
                        && ((crate::types::shared_slice(self.check.expr_ty(x))
                            && crate::types::shared_slice(self.check.expr_ty(y)))
                            || (crate::types::shared_str(self.check.expr_ty(x))
                                && crate::types::shared_str(self.check.expr_ty(y))))) =>
            {
                Err("borrowed place alias".into())
            }
            E::Assign(x, y, _) if wide_int(self.check.expr_ty(x)) => {
                if matches!(x.kind, E::Index(..)) {
                    if let Some(code) = self.overloaded_index_assignment(x, y)? {
                        return Ok(code);
                    }
                    return self.wide_assign_indexed(x, y);
                }
                Ok(format!("{} = {}", self.wide_place(x)?, self.wide_value(y)?))
            }
            E::Assign(x, y, _) => {
                // Overwriting the previous error must not run a user destructor.
                if let E::Unary(UnOp::Deref, field) = x.kind
                    && let E::Field(base, _) = field.kind
                    && self.program.types.is_partial_view(self.check.expr_ty(base).peel_refs())
                    && let Some((ok, error)) = crate::types::result_parts(self.tcx, self.check.expr_ty(x))
                    && ok.is_unit() && matches!(error.kind(), ty::Param(_))
                {
                    self.method_witnesses.push((
                        rustc_span::Symbol::intern("Copy"), self.tcx.mk_args(&[error.into()]),
                    ));
                }
                if let Some(code) = self.branch_choice_assignment(x, y) {
                    return code;
                }
                if let Some(key) = self.expr_local(x)
                    && self.tree_cursors.contains(&key)
                {
                    return self.advance_tree_cursor(key, y);
                }
                if let E::Path(ref path) = x.kind
                    && let Res::Local(key) = self.check.qpath_res(path, x.hir_id)
                    && let Some(width) = self.mutable_chunk_tail_rebinding(y, key)
                    && let Some(alias) = self.mutable_range_aliases.get(&key).cloned()
                {
                    let len = alias.length();
                    let consumed = format!("(({len}) / {width}) * {width}");
                    return Ok(block(&[
                        format!("{} = {} + {consumed}", alias.start, alias.start),
                        "()".into(),
                    ]));
                }
                if let E::Index(base, index, _) = x.kind
                    && let Some(code) = self.ndarray_index(x, base, index, Some(y))?
                {
                    return Ok(code);
                }
                if let Some(code) = self.projected_slice_index(x, Some(y))? {
                    return Ok(code);
                }
                if let E::Unary(UnOp::Deref, getter) = x.kind
                    && let Some((base, index)) = self.unchecked_slice_method(getter, true)
                    && matches!(base.kind, E::Path(_))
                    && let Some(alias) = self.mutable_range_alias(base)
                    && self.check.expr_ty(index) == self.tcx.types.usize
                    && self.plain_copy_data(self.check.expr_ty(x))
                {
                    // Rust evaluates the value before borrowing the destination.
                    let suffix = e.hir_id.local_id.as_u32();
                    let rhs = self.unique_local(format!("baAssigned{suffix}"));
                    let at = self.unique_local(format!("baAt{suffix}"));
                    let ty = self.ty(self.check.expr_ty(x))?;
                    return Ok(block(&[
                        format!("let {rhs}: {ty} = {}", self.value(y)?),
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {}", alias.length()),
                        format!("{}[{} + {at}] = {rhs}", alias.base, alias.start),
                    ]));
                }
                if let Some(code) = self.byte_cursor_assignment(x, y)? {
                    return Ok(code);
                }
                if let Some(code) = self.byte_write_assignment(x, y)? {
                    return Ok(code);
                }
                if let E::Path(ref path) = x.kind
                    && let Res::Def(DefKind::Static { .. }, id) =
                        self.check.qpath_res(path, x.hir_id)
                    && self.program.types.global_objects.contains_key(&id)
                {
                    return self.global_object_access(id, Some(y));
                }
                if let Some(code) = self.mutable_array_whole_assignment(x, y)? {
                    return Ok(code);
                }
                if let Some(code) = self.loan_field_assignment(x, "=", y)? {
                    return Ok(code);
                }
                let chunk_target = {
                    let mut cursor = x;
                    while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
                        cursor = inner;
                    }
                    match cursor.kind {
                        E::Unary(UnOp::Deref, inner) => self.mutable_array_chunk_local(inner),
                        _ => None,
                    }
                };
                if let Some(view) = chunk_target {
                    let rhs =
                        self.unique_local(format!("baChunkRhs{}", e.hir_id.local_id.as_u32()));
                    let array_ty = self.ty(self.check.expr_ty(x))?;
                    let mut lines = vec![format!("let {rhs}: {array_ty} = {}", self.value(y)?)];
                    for i in 0..view.width {
                        lines.push(format!("{} = {rhs}[{i}]", view.lane(i)));
                    }
                    return Ok(block(&lines));
                }
                if let Some(code) = self.overloaded_index_assignment(x, y)? {
                    return Ok(code);
                }
                if let E::Index(base, index, _) = x.kind
                    && let Some(chunk) = self.mutable_slice_chunk(base)
                {
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    let at = self.unique_local(format!("baAt{}", index.hir_id.local_id.as_u32()));
                    return Ok(block(&[
                        format!("let {first} = {}", self.value(y)?),
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {}", chunk.width),
                        format!("{}[{}] = {first}", chunk.source, chunk.position(&at)),
                    ]));
                }
                if let Some((unit_view, unit_ty)) = self.mutable_unit_place(x)? {
                    // Rust evaluates the right side before the destination
                    // place. Keep that order and bind the returned unit view
                    // exactly once before writing its first element.
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    let view =
                        self.unique_local(format!("baUnitAssign{}", e.hir_id.local_id.as_u32()));
                    return Ok(block(&[
                        format!("let {first} = {}", self.value(y)?),
                        format!("let {view}: [{unit_ty}] = {unit_view}"),
                        format!("{view}[0] = {first}"),
                    ]));
                }
                if self.box_write_place(x) {
                    if self.box_replacement_target(x).is_some() {
                        return self.box_replacement(x, y);
                    }
                    if matches!(x.kind, E::Field(..)) {
                        return self.boxed_option_field(x, BoxFieldOp::Replace(y));
                    }
                    return self.box_array_write(x, y);
                }
                if self.payload_stores.contains_key(&x.hir_id)
                    && let E::Index(base, index, _) = x.kind
                {
                    // Keep scalar literals typed even in effectful blocks.
                    // The value precedes the target index in Rust.
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    let ty = self.ty(self.check.expr_ty(x))?;
                    let mut lines = vec![
                        format!("let {first}: {ty} = {}", self.value(y)?),
                        format!(
                            "{}[{}] = {first}",
                            self.expr(base)?,
                            self.slice_bound(index)?
                        ),
                    ];
                    lines.extend(self.assignment_writebacks(x));
                    return Ok(block(&lines));
                }
                let computed = self.computed_mutable_slice_index(x)?;
                let place = if computed.is_some() {
                    String::new()
                } else {
                    self.expr(x)?
                };
                let value = self.value(y)?;
                let replaced = self.check.expr_ty(x);
                if self.program.types.is_partial_view(replaced)
                    && replaced.needs_drop(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
                    && !self.private_empty_slot(x)
                {
                    return Err("replacement of partial value with unknown drop state".into());
                }
                let writebacks = self.assignment_writebacks(x);
                let mut lines = if let Some((view, view_ty, base, index)) = computed {
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    vec![
                        format!("let {first} = {value}"),
                        format!("let {view}: {view_ty} = {base}"),
                        format!("{view}[{index}] = {first}"),
                    ]
                } else if self.assigns_value_first(x, y) {
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    vec![
                        format!("let {first} = {value}"),
                        format!("{place} = {first}"),
                    ]
                } else {
                    vec![format!("{place} = {value}")]
                };
                if lines.len() == 1 && writebacks.is_empty() {
                    return Ok(lines.remove(0));
                }
                lines.extend(writebacks);
                Ok(block(&lines))
            }
            E::AssignOp(op, x, y) => {
                if self.box_write_place(x) {
                    return Err("mutable Box dereference".into());
                }
                if let Some((map_receiver, key, default)) = self.entry_mutation_place(x) {
                    let value_ty = self.check.expr_ty(x);
                    let key_ty = self.check.expr_ty(key).peel_refs();
                    let map_ty = self.check.expr_ty(map_receiver).peel_refs();
                    let hash_map = self.program.types.hash_map(map_ty);
                    let abstract_key = hash_map && matches!(key_ty.kind(), ty::Param(_));
                    if abstract_key {
                        if self.check.expr_ty(key) != key_ty {
                            return Err("entry mutation key".into());
                        }
                        self.require_hash_bounds(key_ty)?;
                    } else if hash_map && !self.program.types.concrete_hash_map(map_ty) {
                        return Err("entry mutation key".into());
                    }
                    let overloaded = self.check.type_dependent_def_id(e.hir_id).is_some();
                    if overloaded
                        || !value_ty.is_numeric()
                        || wide_int(value_ty)
                        || !self.program.types.is_copy(value_ty)
                        || (!abstract_key && !self.program.types.is_copy(key_ty))
                    {
                        return Err("entry mutation shape".into());
                    }
                    let shift = matches!(op.node.as_str(), "<<=" | ">>=");
                    if !(value_ty == self.check.expr_ty(y)
                        || shift && self.check.expr_ty(y).is_integral())
                    {
                        return Err("entry mutation operand".into());
                    }
                    let n = e.hir_id.local_id.as_u32();
                    let rhs = self.unique_local(format!("baEntryOperand{n}"));
                    let k = self.unique_local(format!("baEntryKey{n}"));
                    let d = self.unique_local(format!("baEntryDefault{n}"));
                    let vt = self.ty(value_ty)?;
                    let kt = self.ty(key_ty)?;
                    // Rust evaluates the right side first, then the receiver
                    // place chain, then the entry key and the eager default.
                    let mut lines = vec![format!("let {rhs}: {vt} = {}", self.expr(y)?)];
                    let Some(map) = self.exclusive_place(map_receiver, &mut lines)? else {
                        return Err("entry mutation receiver".into());
                    };
                    let operand = if abstract_key {
                        self.direct_value(key)?
                    } else {
                        self.expr(key)?
                    };
                    lines.push(format!("let {k}: {kt} = {operand}"));
                    let init = match default {
                        Some(value) => self.expr(value)?,
                        None => scalar_default(value_ty).ok_or("entry scalar default")?.to_owned(),
                    };
                    lines.push(format!("let {d}: {vt} = {init}"));
                    let plain = &op.node.as_str()[..op.node.as_str().len() - 1];
                    if hash_map {
                        // ensure consumes the key once, preserves a resident key and
                        // installs the default before the arithmetic can panic.
                        let at = self.unique_local(format!("baEntryAt{n}"));
                        let values = self.unique_local(format!("baEntryValues{n}"));
                        lines.push(format!("let {at}: u64 = {map}.ensure(move {k}, {d})"));
                        lines.push(format!("let {values}: [{vt}] = {map}.values_view_mut()"));
                        lines.push(format!("{values}[{at}] = {values}[{at}] {plain} {rhs}"));
                    } else {
                        if !self.blood_ordered(key_ty) || wide_int(key_ty) {
                            return Err("entry mutation key".into());
                        }
                        let at = self.unique_local(format!("baEntryAt{n}"));
                        lines.push(format!("let {at}: u64 = 0"));
                        lines.push(format!(
                            "while {at} < {map}.len() && {map}[{at}].0 < {k} {{ {at} = {at} + 1 }}"
                        ));
                        // or_insert installs the default before the arithmetic can trap.
                        lines.push(format!(
                            "if !({at} < {map}.len() && {map}[{at}].0 == {k}) {{
    match (try {map}.insert({at}, ({k}, {d}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
}}"
                        ));
                        let cur = self.unique_local(format!("baEntryCurrent{n}"));
                        lines.push(format!("let {cur}: {vt} = {map}[{at}].1"));
                        lines.push(format!("{map}[{at}] = ({k}, {cur} {plain} {rhs})"));
                    }
                    lines.push("()".into());
                    return Ok(block(&lines));
                }
                // A generic operator on a plain numeric local becomes a
                // primitive operation after specialization. Keep computed
                // places blocked because trait calls evaluate the place first.
                let place = self.check.expr_ty(x);
                let operand = self.check.expr_ty(y);
                let op = op.node.as_str();
                let shift = matches!(op, "<<=" | ">>=");
                // The standard forwarding impl delegates to the primitive
                // operation. A plain local has no receiver evaluation effects.
                // Computed places still need the trait's receiver-first order.
                let reference_forward = matches!(x.kind, E::Path(_))
                    && place.is_numeric()
                    && matches!(operand.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == place)
                    && self.check.type_dependent_def_id(e.hir_id).is_some_and(|id| {
                        let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
                        let Some(imp) = self.tcx.impl_of_assoc(target) else {
                            return false;
                        };
                        let args = self.tcx.impl_trait_ref(imp)
                            .instantiate_identity().skip_normalization().args;
                        matches!(self.tcx.crate_name(target.krate).as_str(), "core" | "std")
                            && args.len() == 2
                            && args.type_at(0) == place
                            && matches!(args.type_at(1).kind(),
                                ty::Ref(_, inner, hir::Mutability::Not) if *inner == place)
                    });
                if let Some(code) = self.num_bigint_compound(e, x, y, op)? {
                    return Ok(code);
                }
                if let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                    && !reference_forward
                    && !(self.key.args.is_some()
                        && matches!(x.kind, E::Path(_))
                        && place.is_numeric()
                        && (place == operand || shift && operand.is_integral()))
                {
                    // Overloaded assignment evaluates the receiver before the
                    // operand, just like an explicit AddAssign::add_assign call.
                    // Materialize computed indices at that point; the witness
                    // call itself then evaluates only the RHS before dispatch.
                    let mut setup = Vec::new();
                    let indexed = matches!(x.kind, E::Index(..) | E::Field(..))
                        && !self.local_field_place(x);
                    if indexed {
                        let stable = self.stable_compound_place(x, &mut setup, true)
                            .map_err(|_| "overloaded compound place".to_owned())?;
                        self.loan_receivers.insert(x.hir_id, stable);
                    }
                    let lowered = (|| {
                        if let Some(owner) = self.bound_trait(id, place) {
                            return self.call_operation(e, owner, id, &[x, y], false);
                        }
                        if let Some(owner) = self.tcx.trait_of_assoc(id)
                            && self.projected_receiver(place)
                        {
                            return self.call_operation(e, owner, id, &[x, y], false);
                        }
                        let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
                        if target.is_local() {
                            return self.invoke_instantiated(
                                self.call_key(target, types)?,
                                &[x, y],
                                None,
                                Some(types),
                                None,
                                None,
                            );
                        }
                        if let Some(code) = self.external_mir_mut_call(target, types, e, &[x, y])?
                        {
                            return Ok(code);
                        }
                        Err("overloaded compound assignment".into())
                    })();
                    if indexed {
                        self.loan_receivers.remove(&x.hir_id);
                        setup.push(lowered?);
                        return Ok(block(&setup));
                    }
                    return lowered;
                }
                if wide_int(place) {
                    if matches!(x.kind, E::Index(..)) {
                        return self.wide_compound_indexed(x, y, op);
                    }
                    let lhs = self.wide_place(x)?;
                    let value = self.wide_compound_value(x, y, op)?;
                    return Ok(format!("{lhs} = {value}"));
                }
                if let Some(code) = self.loan_field_assignment(x, op, y)? {
                    return Ok(code);
                }
                // Rust evaluates the RHS of a builtin compound assignment
                // before evaluating the destination place, including indices.
                let source = self.ty(place)?;
                let value = if shift {
                    self.shift_count(place, y)?
                } else {
                    self.expr(y)?
                };
                let rhs = self.unique_local(format!("baOperand{}", e.hir_id.local_id.as_u32()));
                let mut lines = vec![format!("let {rhs}: {source} = {value}")];
                if place.is_bool() {
                    let logical = match op {
                        "&=" => "&&",
                        "|=" => "||",
                        "^=" => "!=",
                        _ => return Err("compound boolean operator".into()),
                    };
                    // The logical expression may short-circuit only after the
                    // operand and every effectful index have been evaluated.
                    let lhs = self.stable_compound_place(x, &mut lines, true)
                        .map_err(|_| "compound boolean place")?;
                    lines.push(format!("{lhs} = {lhs} {logical} {rhs}"));
                    lines.extend(self.assignment_writebacks(x));
                    return Ok(block(&lines));
                }
                let computed = self.computed_mutable_slice_index(x)?;
                let assignment = if let Some((view, _, _, index)) = &computed {
                    format!("{view}[{index}] {op} {rhs}")
                } else if let E::Unary(hir::UnOp::Deref, reference) = x.kind
                    && let Some(target) = self.mutable_slice_place_at(reference, Some(&mut lines))?
                {
                    format!("{target} {op} {rhs}")
                } else {
                    format!("{} {op} {rhs}", self.expr(x)?)
                };
                if let Some((unit_view, unit_ty)) = self.mutable_unit_place(x)? {
                    let view =
                        self.unique_local(format!("baUnitAssign{}", e.hir_id.local_id.as_u32()));
                    lines.push(format!("let {view}: [{unit_ty}] = {unit_view}"));
                    lines.push(format!("{view}[0] {op} {rhs}"));
                    return Ok(block(&lines));
                }
                if let Some((view, view_ty, base, _)) = computed {
                    lines.push(format!("let {view}: {view_ty} = {base}"));
                }
                lines.push(assignment);
                lines.extend(self.assignment_writebacks(x));
                Ok(block(&lines))
            }
            E::If(..) | E::Let(_) | E::Loop(_, _, LoopSource::While | LoopSource::Loop, _) => {
                self.conditional_expr(e)
            }
            E::Break(dest, None) if self.loop_jump(&dest) => Ok("break".into()),
            E::Break(dest, None) => self.break_from_while(e, &dest),
            // The value of a tail loop is already the function's return
            // value. Keep loop exits nested in a larger expression separate.
            E::Break(dest, Some(value))
                if !self.in_closure
                    && self.fmt_target.is_none()
                    && self.writebacks.is_empty()
                    && self.loop_jump(&dest)
                    && dest.target_id.is_ok_and(|id| self.result_exits.contains(&id))
                    && self.check.expr_ty(value).ty_adt_def().is_some_and(|def| {
                        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    }) =>
            {
                Ok(format!("return {}", self.return_value(value)?))
            }
            E::Break(dest, Some(value))
                if self.fmt_target.is_none()
                    && self.writebacks.is_empty()
                    && self.loop_jump(&dest) =>
            {
                Ok(format!("break {}", self.direct_value(value)?))
            }
            E::Continue(dest) if self.loop_jump(&dest) => Ok("continue".into()),
            // A closure literal is its own Blood function.
            E::Ret(Some(value))
                if self.in_closure
                    && self.closure_output.is_some_and(|output| {
                        self.check.expr_ty(value) == output
                            && (result_parts(self.tcx, output).is_some()
                                || output.ty_adt_def().is_some_and(|d| {
                                    self.tcx.is_lang_item(d.did(), crate::LangItem::Option)
                                }))
                    })
                    && self.writebacks.is_empty() =>
            {
                Ok(format!("return {}", self.expr(value)?))
            }
            E::Ret(_) if self.in_closure => Err("early return from iterator closure".into()),
            E::Ret(None) => {
                if self.writebacks.is_empty() {
                    return Ok("return".into());
                }
                let mut lines = self
                    .writebacks
                    .iter()
                    .map(|writeback| writeback.store.clone())
                    .collect::<Vec<_>>();
                lines.push("return".into());
                Ok(block(&lines))
            }
            E::Ret(Some(x)) if self.fmt_target.is_some() => {
                let buf = self.fmt_buffer().unwrap();
                if self.fmt_ok_unit(x) {
                    Ok(format!("return {buf}"))
                } else {
                    let value = self.expr(x)?;
                    Ok(block(&[value, format!("return {buf}")]))
                }
            }
            E::Ret(Some(x)) => {
                let value = self.return_value(x)?;
                let exit = if value.starts_with("fail ") {
                    value
                } else {
                    format!("return {value}")
                };
                if self.writebacks.is_empty() {
                    return Ok(exit);
                }
                let mut lines = self
                    .writebacks
                    .iter()
                    .map(|writeback| writeback.store.clone())
                    .collect::<Vec<_>>();
                lines.push(exit);
                Ok(block(&lines))
            }
            E::Field(x, _) if let Some((site, field)) = &self.program.functions[&self.key].success_field
                && *site == e.hir_id =>
            {
                Ok(format!("{}.{field}.clone()", self.expr(x)?))
            }
            E::Field(x, field) if self.static_slice(x, field.name).is_some() => {
                self.static_slice_read(x, field)
            }
            E::Field(x, field) => {
                if let Some(read) = self.narrowed_read(x, field.name) {
                    return read;
                }
                if matches!(x.kind, E::MethodCall(_, _, [], _))
                    && let Some(read) = self.thread_owner_field(e, x)?
                {
                    return Ok(read);
                }
                let node = self.check.expr_ty_adjusted(x).peel_refs();
                if let Some(tree) = self.program.types.binary_edge(node, field.name) {
                    let item = self.tree_item(node)?;
                    let rows = self.unique_local(format!("baBranch{}", e.hir_id.local_id.as_u32()));
                    let base = if let Some(value) = self.stack_top_field(e, x) {
                        value?
                    } else {
                        self.expr(x)?
                    };
                    return Ok(block(&[
                        format!("let {rows} = ({base}).{}.clone()", ident(field)),
                        format!("{}<{item}>(mut {rows})", tree.open),
                    ]));
                }
                if matches!(x.kind, E::MethodCall(_, _, [], _))
                    && let Some((read, receiver, cell)) = self.program.types.cell_read(
                        self.tcx.hir_body_owned_by(self.id.expect_local()),
                    )
                    && read == e.hir_id
                {
                    let mut snapshot = self.expr(receiver)?;
                    if let Some(cell) = cell {
                        snapshot.push_str(&format!(".{}", ident(cell)));
                    }
                    let value = self.unique_local("baState".to_owned());
                    let copy = if self.check.expr_ty(e).ty_adt_def()
                        .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
                    {
                        ".clone()"
                    } else {
                        ""
                    };
                    return Ok(format!(
                        "match {snapshot} {{ .Some({value}) => {value}.{}{copy}, .None => {{ assert false }} }}",
                        ident(field)
                    ));
                }
                let unary_tuple = matches!(
                    self.check.expr_ty_adjusted(x).peel_refs().kind(),
                    ty::Tuple(fields) if fields.len() == 1
                ) || matches!(
                    self.check.expr_ty(x).peel_refs().kind(),
                    ty::Tuple(fields) if fields.len() == 1
                );
                if let Some((base, width, element)) = self.direct_array_chunks_rest_parts(e) {
                    let n = e.hir_id.local_id.as_u32();
                    let source = self.unique_local(format!("baDirectRest{n}"));
                    let len = self.unique_local(format!("baDirectRestLen{n}"));
                    return Ok(block(&[
                        format!(
                            "let {source}: [{}] = {}",
                            self.ty(element)?,
                            self.expr(base)?
                        ),
                        format!("let {len}: u64 = {source}.len() / {width}"),
                        format!("{source}[{len} * {width}..]"),
                    ]));
                }
                let name = if matches!(
                    self.check.expr_ty_adjusted(x).peel_refs().kind(),
                    ty::Tuple(_)
                ) {
                    if unary_tuple {
                        format!("field{field}")
                    } else {
                        field.to_string()
                    }
                } else if self
                    .program
                    .types
                    .integer_range(self.check.expr_ty_adjusted(x).peel_refs())
                {
                    (if field.name.as_str() == "start" {
                        "0"
                    } else {
                        "1"
                    })
                    .into()
                } else {
                    ident(field)
                };
                // A custom Deref can run code and select a different owner.
                // Looking up the field on the wrapper would bypass that call.
                if self.check.expr_ty(x).peel_refs().ty_adt_def()
                    .is_some_and(|d| d.did().is_local())
                    && self.check.expr_adjustments(x).iter().any(|a| {
                        matches!(a.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                    })
                {
                    return Err("custom field dereference".into());
                }
                Ok(format!("{}.{name}", self.expr(x)?))
            }
            E::Index(x, index, _) if self.range_full(index) && ty.peel_refs().is_str() => {
                Ok(format!("({}).clone()", self.expr(x)?))
            }
            E::Index(x, index, _) if self.range_full(index) && ty.peel_refs().is_slice() => {
                Ok(format!("{}[..]", self.slice_operand(x)?))
            }
            E::Index(x, index, _) if let Some(path) = self.forwarded_vec_index(e, x, index) => {
                let source = format!("{}{path}", self.expr(x)?);
                if self.partial_range(index) {
                    self.slice_range_expr(x, index, source)
                } else {
                    Ok(format!("{source}[{}]", self.expr(index)?))
                }
            }
            E::Index(x, index, _) if self.partial_range(index) => {
                let result = if let Some(range) = self.inline_range(index) {
                    format!("{}[{}]", self.slice_operand(x)?, range)
                } else {
                    self.partial_slice(x, index)?
                };
                let base_text = {
                    let ty = self.check.expr_ty(x).peel_refs();
                    ty.is_str()
                        || ty
                            .ty_adt_def()
                            .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
                };
                if self.own_text_views && base_text {
                    Ok(format!("({result}).clone()"))
                } else {
                    Ok(result)
                }
            }
            E::Index(x, index, _) => {
                if let Some(code) = self.ndarray_index(e, x, index, None)? {
                    return Ok(code);
                }
                if let Some(witness) = self.param_deref_witness(e, x)? {
                    // Reading an element of the deref target is exact through
                    // the witness view; mutations stay a TODO because witness
                    // views are immutable in Blood 0.0.19.
                    return Ok(format!("({witness})[{}]", self.slice_bound(index)?));
                }
                if let Some(chunk) = self.mutable_slice_chunk(x) {
                    let suffix = index.hir_id.local_id.as_u32();
                    let at = self.unique_local(format!("baSliceChunkAt{suffix}"));
                    // The check lives inside the index: a block around the
                    // element would make `f(&mut c[i])` change a copy.
                    let checked = block(&[
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {}", chunk.width),
                        at,
                    ]);
                    return Ok(format!(
                        "{}[{}]",
                        chunk.source,
                        chunk.position(&checked)
                    ));
                }
                if let Some(alias) = self.mutable_range_alias(x)
                    && matches!(x.kind, E::Path(_))
                {
                    let suffix = index.hir_id.local_id.as_u32();
                    let at = self.unique_local(format!("baRangeAliasAt{suffix}"));
                    let checked = block(&[
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {} - {}", alias.end, alias.start),
                        at,
                    ]);
                    return Ok(format!("{}[{} + {checked}]", alias.base, alias.start));
                }
                if let Some(place) = self.mutable_array_chunk_place(x, index)? {
                    return Ok(place);
                }
                if let Some((_, view)) = self.array_chunks_local(x) {
                    let at =
                        self.unique_local(format!("baChunkAt{}", index.hir_id.local_id.as_u32()));
                    let value = self.array_chunk_value(&view, &at);
                    return Ok(block(&[
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {}", view.len),
                        value,
                    ]));
                }
                if let Some((base, width, element, _)) = self.direct_array_chunks_parts(x) {
                    let n = index.hir_id.local_id.as_u32();
                    let source = self.unique_local(format!("baDirectChunks{n}"));
                    let len = self.unique_local(format!("baDirectChunksLen{n}"));
                    let at = self.unique_local(format!("baChunkAt{n}"));
                    let view = ArrayChunks {
                        source: source.clone(),
                        len: len.clone(),
                        width,
                        array_ty: String::new(),
                    };
                    let value = self.array_chunk_value(&view, &at);
                    return Ok(block(&[
                        format!(
                            "let {source}: [{}] = {}",
                            self.ty(element)?,
                            self.expr(base)?
                        ),
                        format!("let {len}: u64 = {source}.len() / {width}"),
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("assert {at} < {len}"),
                        value,
                    ]));
                }
                if crate::types::mutable_slice(self.check.expr_ty(x))
                    && self.place_root(x).is_none()
                {
                    let n = e.hir_id.local_id.as_u32();
                    let view = self.unique_local(format!("baMutSlice{n}"));
                    let view_ty = self
                        .program
                        .types
                        .signature_type(self.check.expr_ty_adjusted(x))?;
                    return Ok(block(&[
                        format!("let {view}: {view_ty} = {}", self.expr(x)?),
                        format!("{view}[{}]", self.expr(index)?),
                    ]));
                }
                let container = self.check.expr_ty(x).peel_refs();
                if self.program.types.hash_map(container) || self.program.types.hash_set(container)
                {
                    if let Some(value) = self.generic_hash_index(e, x, index)? {
                        return Ok(value);
                    }
                    // A missing key panics in Rust after the receiver and the key.
                    let value_ty = match container.kind() {
                        ty::Adt(_, cargs) if self.program.types.concrete_hash_map(container) => {
                            cargs.type_at(1)
                        }
                        ty::Adt(_, cargs) if self.program.types.hash_set(container) => cargs.type_at(0),
                        _ => return Err("hash index shape".into()),
                    };
                    if self.program.types.hash_set(container)
                        || !self.program.types.cloneable_data(value_ty)
                    {
                        return Err("hash index value".into());
                    }
                    if !self
                        .program
                        .types
                        .cloneable_data(self.check.expr_ty(index).peel_refs())
                    {
                        return Err("hash index key".into());
                    }
                    let recv = self.expr(x)?;
                    let key = self.expr(index)?;
                    let n = e.hir_id.local_id.as_u32();
                    let found = self.unique_local(format!("baHashHit{n}"));
                    return Ok(block(&[
                        format!("let {found} = (try {recv}.get({key})).ok()"),
                        format!(
                            "match {found} {{\n    .Some(v) => v,\n    .None => assert false,\n}}"
                        ),
                    ]));
                }
                let snapshot = self.snapshot_index(x, index, ty);
                // Rust evaluates the place before the index but reads the element
                // afterwards. An index can replace the box or change its contents.
                if snapshot && container.is_box() && !self.repeatable_index(index) {
                    if !self.local_field_place(x) {
                        return Err("computed boxed array read".into());
                    }
                    let at = self.unique_local(format!("baBoxIndex{}", e.hir_id.local_id.as_u32()));
                    return Ok(block(&[
                        format!("let {at}: u64 = {}", self.expr(index)?),
                        format!("{}[{at}]", self.slice_operand(x)?),
                    ]));
                }
                if !self.range_full(index) && !self.builtin_index(x, index) && !snapshot {
                    let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
                        return Err("overloaded index".into());
                    };
                    if self.tcx.lang_items().index_trait() != Some(self.tcx.parent(id)) {
                        return Err("overloaded index".into());
                    }
                    if self.program.types.tree_map(container) {
                        return self.edit_map(x, container, "index", std::slice::from_ref(index));
                    }
                    let function = &self.program.functions[&self.key];
                    if self.check.expr_ty(index) == self.tcx.types.usize
                        && let ty::Adt(def, args) = container.kind()
                        && self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                        && self.program.types.global_allocator(args)
                        && args.type_at(0) == ty
                        && self.local_field_place(x)
                        && ((function.snapshot_borrows
                            && function.projection_copies.contains(&self.ty(ty)?))
                            || (self.key.args.is_some() && ty.is_primitive() && !wide_int(ty)
                                && self.program.functions.get(&Key::original(self.id))
                                    .is_some_and(|generic| generic.snapshot_borrows
                                        && !generic.projection_copies.is_empty())))
                    {
                        if ty.has_non_region_param() {
                            self.method_witnesses.push((
                                rustc_span::Symbol::intern("Copy"), self.tcx.mk_args(&[ty.into()]),
                            ));
                        }
                        return Ok(format!("{}[{}]", self.direct_value(x)?, self.expr(index)?));
                    }
                    let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
                    if !target.is_local() {
                        if self.check.expr_ty(index) == self.tcx.types.usize
                            && (ty.is_primitive() || matches!(ty.kind(), ty::Param(_))
                                && self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), ty))
                            && !wide_int(ty)
                            && let Some(layout) = transparent::transparent_array(self.tcx, container)
                            && layout.element == ty
                            && self.program.types.is_copy(container)
                            && let Some(text) = self.external_mir_call(target, types, e, &[x, index])?
                        {
                            return Ok(text);
                        }
                        // Evaluate the resolved Index implementation on the
                        // shared view. The MIR inliner must establish the
                        // conversion and perform range and UTF-8 checks.
                        if self.program.functions[&self.key].cursor.as_ref()
                            .is_some_and(|cursor| cursor.read == x.hir_id)
                            && matches!(container.kind(), ty::Slice(_) | ty::Str)
                            && ty == container
                            && self.program.types.is_copy(self.check.expr_ty(index))
                            && let Some(text) = self.external_mir_call(target, types, e, &[x, index])?
                        {
                            return Ok(text);
                        }
                        // Index with a tuple key can return a shared reference to
                        // a Copy record. Inline the actual Index implementation,
                        // including bounds checks, before projecting the value.
                        if matches!(self.check.expr_ty(index).kind(), ty::Tuple(keys)
                            if keys.iter().all(|key| key.is_integral() && !wide_int(key)))
                            && matches!(self.check.expr_ty_adjusted(x).kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == container)
                            && self.program.types.is_copy(ty)
                            && !self.program.types.borrowed(ty)
                            && let Some(text) = self.external_mir_call(target, types, e, &[x, index])?
                        {
                            return Ok(text);
                        }
                        return Err("overloaded index".into());
                    }
                    return self.invoke_instantiated(
                        self.call_key(target, types)?,
                        &[x, index],
                        None,
                        Some(types),
                        None,
                        None,
                    );
                }
                let base = self.slice_operand(x)?;
                let element = format!("{}[{}]", base, self.expr(index)?);
                // A string read from a literal table must outlive the temporary array.
                if ty.peel_refs().is_str()
                    && let E::Path(path) = &x.kind
                    && matches!(
                        self.check.qpath_res(path, x.hir_id),
                        Res::Def(
                            hir::def::DefKind::Const | hir::def::DefKind::Static { .. },
                            _
                        )
                    )
                {
                    return Ok(format!("{element}.clone()"));
                }
                Ok(element)
            }
            E::Cast(..) if let Some(binding) = self.program.types.rc_address(self.check.raw, e) => {
                self.rc_address(binding)
            }
            E::Cast(x, _)
                if ty.peel_refs().is_slice()
                    && matches!(self.check.expr_ty(x).peel_refs().kind(), ty::Array(..)) =>
            {
                // b".." as &[u8]: the array value becomes a slice view; the
                // annotated binding performs the coercion once.
                let value = self.expr(x)?;
                Ok(format!(
                    "{{ let baSliceCast: {} = {value}; baSliceCast }}",
                    self.ty(ty.peel_refs())?
                ))
            }
            // A cast with the same source and target type is a no-op in Rust;
            // preserving the operand also preserves its single evaluation.
            E::Cast(x, _) if self.check.expr_ty(x) == ty => self.expr(x),
            E::Cast(x, _) if ty.is_integral() && self.check.expr_ty(x).is_enum() => {
                self.enum_cast(x, ty)
            }
            E::Cast(x, _)
                if (ty.is_numeric() && self.check.expr_ty(x).is_numeric())
                    || (ty.is_integral() && self.check.expr_ty(x).is_bool())
                    || (ty.is_integral() && self.check.expr_ty(x).is_char())
                    || (ty.is_char() && self.check.expr_ty(x) == self.tcx.types.u8) =>
            {
                self.scalar_conversion(x, ty)
            }
            E::Repeat(value, _) => self.array_repeat(e, value, false),
            E::Array(xs) | E::Tup(xs) => {
                // Storing an exclusive borrow would copy its referent and lose
                // every later write through it.
                if xs.iter().any(|x| {
                    matches!(
                        self.check.expr_ty_adjusted(x).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    )
                }) {
                    return Err("stored mutable borrow".into());
                }
                // A match inspects the tuple in place. In particular, derived
                // equality matches two shared references to recursive values.
                // Copying both trees on each descent changes its cost and can
                // exhaust the stack before the first unequal variant.
                let inspected = matches!(self.tcx.parent_hir_node(e.hir_id),
                    hir::Node::Expr(parent) if matches!(parent.kind,
                        E::Match(head, _, MatchSource::Normal) if head.hir_id == e.hir_id));
                let values = xs
                    .iter()
                    .map(|x| {
                        let value = self.direct_value(x)?;
                        // A tuple does not propagate a numeric type to its
                        // elements in Blood, while rustc has already inferred it.
                        let value = if {
                            let mut inner = x;
                            while let E::AddrOf(_, _, next) | E::DropTemps(next) | E::Use(next, _) =
                                inner.kind
                            {
                                inner = next;
                            }
                            matches!(inner.kind, E::Lit(_))
                                && self.check.expr_ty(x).peel_refs().is_integral()
                                && !wide_int(self.check.expr_ty(x).peel_refs())
                        } {
                            format!("{value}{}", self.ty(self.check.expr_ty(x).peel_refs())?)
                        } else {
                            value
                        };
                        let item_ty = self.check.expr_ty_adjusted(x);
                        // Stored literals own their elements in Blood. A shared
                        // borrow can only become a snapshot of inert data.
                        Ok(
                            if crate::types::shared_str(self.check.expr_ty(x))
                                || (!inspected
                                    && self.program.types.snapshot_ref(item_ty)
                                    && self.program.types.snapshot_cloneable_data(item_ty))
                            {
                                format!("({value}).clone()")
                            } else {
                                value
                            },
                        )
                    })
                    .collect::<Result<Vec<_>, String>>()?
                    .join(", ");
                if matches!(e.kind, E::Array(_)) {
                    Ok(format!("[{values}]"))
                } else if xs.len() == 1 {
                    Ok(format!("(BaTuple1 {{ field0: {values} }})"))
                } else {
                    Ok(format!("({values})"))
                }
            }
            E::Struct(_, fields, hir::StructTailExpr::Base(base)) => {
                self.struct_update(ty, fields, base)
            }
            E::Struct(_, [start, end], hir::StructTailExpr::None)
                if self.program.types.integer_range(ty) =>
            {
                if start.ident.name.as_str() != "start" {
                    return Err("reversed range fields".into());
                }
                Ok(format!(
                    "({}, {})",
                    self.value(start.expr)?,
                    self.value(end.expr)?
                ))
            }
            E::Struct(_path, fields, hir::StructTailExpr::None)
                if crate::types::loan_wrapper_inner(self.tcx, ty).is_some() && fields.len() == 1 =>
            {
                if !self.loan_wrapper_position_allowed(e.hir_id) {
                    return Err("stored loan wrapper".into());
                }
                self.value(fields[0].expr)
            }
            E::Struct(path, fields, hir::StructTailExpr::None) => {
                if self.program.functions[&self.key].params.is_empty()
                    && fields.iter().any(|field| {
                        matches!(field.expr.peel_borrows().kind, E::Array([]))
                            && crate::types::shared_slice(self.check.expr_ty_adjusted(field.expr))
                    })
                    && !self.program.functions[&self.key].snapshot_borrows
                {
                    return Err("temporary empty slice stored in returned record".into());
                }
                if let Some(holder) = &self.program.functions[&self.key].snapshot_holder
                    && holder.site == e.hir_id
                {
                    return self.snapshot_holder_value(holder, fields, ty);
                }
                if let Some((constructor, lender)) = self.program.functions[&self.key].field_slice.as_ref()
                    .and_then(|view| view.projected_cursor())
                    && constructor == e.hir_id
                {
                    return self.projected_cursor_value(lender, fields, ty);
                }
                if let [field] = fields
                    && self.program.types.mutable_chunk_sources.get(&self.id)
                        .is_some_and(|source| source.constructor == e.hir_id)
                {
                    return self.live_chunk_constructor(e, field);
                }
                let ceded = |field: &hir::ExprField<'tcx>| self.ceded_field(ty, field.ident.name);
                if fields.iter().any(|field| ceded(field) && !self.ceded_argument(field.expr)) {
                    return Err("lent owner is used after its loan".into());
                }
                // Returning a moved lifetime-bearing owner alongside other
                // views can invalidate a loan of that owner. Until we track
                // the lenders through local calls, reject ambiguous siblings.
                if fields.iter().filter(|field| {
                    !ceded(field) && self.check.expr_ty(field.expr).walk().any(|arg| arg.as_region().is_some())
                }).take(2).count() == 2 {
                    let function = &self.program.functions[&self.key];
                    let body = self.tcx.hir_body_owned_by(self.id.expect_local());
                    for field in fields {
                        if !ceded(field)
                            && let E::Path(ref path) = field.expr.kind
                            && let Res::Local(binding) = self.check.qpath_res(path, field.expr.hir_id)
                            && self.check.expr_ty(field.expr).walk().any(|arg| arg.as_region().is_some())
                            && function.owned.iter().any(|index| matches!(
                                body.params[*index].pat.kind,
                                PatKind::Binding(_, id, _, _) if id == binding
                            ))
                        {
                            return Err("moved owner with unresolved sibling views".into());
                        }
                    }
                }
                let mut name = self.constructor_name(e)?;
                if let Res::Def(hir::def::DefKind::Variant, id) =
                    self.check.qpath_res(path, e.hir_id)
                {
                    name.push_str(&format!(".{}", ident(self.tcx.item_name(id))));
                }
                let def_has_drop = ty.ty_adt_def().is_some_and(|def| def.has_dtor(self.tcx));
                let initial = ty.ty_adt_def().is_some_and(|def| self.program.types.initial_records.contains_key(&def.did()))
                    && self.program.functions[&self.key].variant_output.as_ref().is_some_and(|proof| proof.constructs(e.hir_id));
                let partial_fields = if !initial && self.program.types.is_partial_view(ty)
                    && let ty::Adt(def, _) = ty.kind()
                {
                    self.program.types.views.get(&def.did()).map(|view| &view.fields)
                } else {
                    None
                };
                let mut entries = Vec::new();
                for field in fields {
                    if let Some(entry) = self.boxed_callback_field(ty, field) {
                        entries.push(entry?);
                        continue;
                    }
                    if let Some(entry) = self.narrowed_field(ty, field) {
                        entries.push(entry?);
                        continue;
                    }
                    if initial && def_has_drop && self.check.expr_ty(field.expr).ty_adt_def().is_some_and(|def| def.is_phantom_data()) {
                        continue;
                    }
                    if initial && self.check.expr_ty_adjusted(field.expr).is_raw_ptr() {
                        if !self.direct_null_mut(field.expr) {
                            return Err("non-null initial link".into());
                        }
                        entries.push(format!("{}: 0u64", ident(field.ident)));
                        continue;
                    }
                    if partial_fields.is_some_and(|fields| !fields.contains_key(&field.ident.name)) {
                        if self.program.functions[&self.key].output_constructor == Some(e.hir_id)
                            && self.webp_opened_field(field.expr)
                        {
                            entries.push(format!("baHost: {}", self.expr(field.expr)?));
                            continue;
                        }
                        if !def_has_drop
                            && (self.representation_empty_expr(field.expr)
                                || self.empty_field_constructor(field.expr).is_some())
                        {
                            continue;
                        }
                        return Err("construction of omitted partial field".into());
                    }
                    let field_ty = self.check.expr_ty(field.expr).peel_refs();
                    if crate::types::cow_str(self.tcx, field_ty)
                        || crate::types::cow_byte_slice(self.tcx, field_ty)
                    {
                        self.program.functions[&self.key].cow_observed.set(true);
                    }
                    // None has no payload. The declared field provides the
                    // type even for an opaque, host-owned error resource.
                    let edge = self.program.types.binary_edge(ty, field.ident.name);
                    let function = &self.program.functions[&self.key];
                    let value = if let Some(meta) = function.cursor.as_ref().and_then(|c| c.metadata.as_ref())
                        .or_else(|| function.query.as_ref().and_then(|q| q.retained.as_ref()))
                        && meta.literal == e.hir_id
                    {
                        let value = self.expr(field.expr)?;
                        if meta.payload == field.expr.hir_id {
                            format!("move {value}")
                        } else {
                            value
                        }
                    } else if let E::Repeat(value, _) = field.expr.kind
                        && let Some(def) = ty.ty_adt_def().filter(|def| def.is_struct())
                        && let Some(decl) = def.non_enum_variant().fields.iter()
                            .find(|decl| decl.name == field.ident.name)
                        && let ty::Array(_, length) = self.tcx.type_of(decl.did)
                            .instantiate_identity().skip_normalization().kind()
                        && matches!(length.kind(), ty::ConstKind::Param(_))
                    {
                        // Specialization fixes N, but the shared struct declaration
                        // still represents its [T; N] field as Vec<T>.
                        self.array_repeat(field.expr, value, true)?
                    } else if self.program.types.key_table_field(ty, field.ident.name) {
                        let builder = self
                            .key_table_builder(field.expr)
                            .ok_or("stateful hash table initializer")?;
                        format!("(Map.new(), {})", self.value(builder)?)
                    } else if let E::Path(ref path) = field.expr.kind
                        && let Res::Def(hir::def::DefKind::Ctor(..), ctor) =
                            self.check.qpath_res(path, field.expr.hir_id)
                        && self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionNone)
                    {
                        if edge.is_some() {
                            entries.push(format!("{}: []", ident(field.ident)));
                            continue;
                        }
                        ".None".into()
                    } else if function.sibling_snapshot == Some(field.expr.hir_id) {
                        format!("({}).clone()", self.direct_value(field.expr)?)
                    } else if wide_int(self.check.expr_ty(field.expr)) {
                        self.direct_value(field.expr)?
                    } else if self.program.functions[&self.key].field_slice.as_ref()
                        .is_some_and(|view| view.borrow == field.expr.hir_id || view.moved_payload(field.expr.hir_id))
                    {
                        self.expr(field.expr)?
                    } else if self.constructor_param_slice(ty, field)
                        && crate::types::shared_slice_through_refs(
                            self.check.expr_ty_adjusted(field.expr),
                        )
                    {
                        let mut element_ty = self.check.expr_ty_adjusted(field.expr);
                        while let ty::Ref(_, inner, hir::Mutability::Not) = element_ty.kind() {
                            element_ty = *inner;
                        }
                        let generic_element = matches!(
                            element_ty.kind(),
                            ty::Slice(element) if element.has_non_region_param()
                        );
                        if generic_element {
                            let element = match element_ty.kind() {
                                ty::Slice(element) => *element,
                                _ => return Err("generic slice snapshot field".into()),
                            };
                            let sealed = if element.is_numeric() || element.is_bool() {
                                !crate::types::wide_int(element)
                            } else if let ty::Param(param) = element.kind() {
                                self.program.types.sealed_scalar_param(self.id, param.index)
                            } else {
                                false
                            };
                            if !sealed {
                                return Err("generic slice snapshot field".into());
                            }
                            // The conversion result is consumed before it can
                            // escape. Shared slice memory is immutable for the
                            // Rust borrow, so copying these bitwise scalar
                            // elements once is the exact owned snapshot.
                            self.snapshot_slice_conversions.insert(field.expr.hir_id);
                            let element_text = self.ty(element)?;
                            let copy = self.copy_witness(element)?;
                            let source = self.expr(field.expr)?;
                            let slice = self.unique_local(format!(
                                "baSnapshotSlice{}",
                                field.expr.hir_id.local_id.as_u32()
                            ));
                            let items = self.unique_local(format!(
                                "baSnapshotItems{}",
                                field.expr.hir_id.local_id.as_u32()
                            ));
                            let at = self.unique_local(format!(
                                "baSnapshotAt{}",
                                field.expr.hir_id.local_id.as_u32()
                            ));
                            format!(
                                "{{\n let {slice}: [{element_text}] = {source}\n let {items}: Vec<{element_text}> = []\n for {at} in 0u64..{slice}.len() {{ {items}.push({copy}.copy_value({slice}[{at}])) }}\n {items}\n}}"
                            )
                        } else {
                            format!("(({})[..]).to_vec()", self.expr(field.expr)?)
                        }
                    } else {
                        let adjusted = self.check.expr_ty_adjusted(field.expr);
                        if matches!(adjusted.kind(), ty::Ref(_, _, hir::Mutability::Not))
                            && !self.program.types.snapshot_ref(adjusted)
                        {
                            return Err("borrowed snapshot field".into());
                        }
                        if self.fmt_target.is_some()
                            && let ty::Ref(_, inner, hir::Mutability::Not) = *adjusted.kind()
                            && self.expr_local(field.expr).is_some()
                            && let Some(snapshot) = self.fmt_record_snapshot(inner, field.expr)?
                        {
                            snapshot
                        } else {
                            self.value(field.expr)?
                        }
                    };
                    let value = if let Some(tree) = edge {
                        let item = self.tree_item(ty)?;
                        format!("{}<{item}>(move {value})", tree.pack)
                    } else if let Some(tree) = self.program.types.tree(ty)
                        && tree.children == field.ident.name
                    {
                        let item = self.tree_item(ty)?;
                        format!("{}<{item}>(move {value})", tree.pack)
                    } else {
                        value
                    };
                    entries.push(format!("{}: {}", ident(field.ident), value));
                }
                Ok(format!("{name} {{ {} }}", entries.join(", ")))
            }
            E::Call(fun, [message])
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.is_lang_item(id, crate::LangItem::Panic)
                    && matches!(message.kind, E::Lit(lit) if matches!(lit.node, LitKind::Str(text, _) if text.as_str() == "internal error: entered unreachable code")) =>
            {
                Ok("assert false".into())
            }
            E::Call(fun, args)
                if matches!(fun.kind, E::Field(..))
                    && matches!(self.check.expr_ty(fun).kind(), ty::Param(_)) =>
            {
                self.stored_callback(e, fun, args)
            }
            E::Call(fun, [arg])
                if let E::Field(base, field) = fun.kind
                    && let Some(result) = self.boxed_callback_call(base, field.name, arg) =>
            {
                result
            }
            E::Call(fun, args) => self.with_callee(fun, |lower| lower.call(e, fun, args)),
            E::MethodCall(_, receiver, args, _) => {
                if args.is_empty() && self.inherited_by_ref(e, receiver) {
                    return self.expr(receiver);
                }
                let call = if let Some(&field) = self.tree_call_fields.get(&e.hir_id) {
                    self.scoped_tree_call(e, field, receiver, args)?
                } else {
                    self.method(e, receiver, args)?
                };
                if let Some(store) = self.payload_stores.get(&e.hir_id) {
                    if self.check.expr_ty(e).is_unit() {
                        return Ok(block(&[call, store.clone()]));
                    }
                    // Vec::remove returns the removed element. Commit only
                    // after the call succeeds and preserve that value.
                    let result =
                        self.unique_local(format!("baRemoved{}", e.hir_id.local_id.as_u32()));
                    return Ok(block(&[
                        format!("let {result} = {call}"),
                        store.clone(),
                        result,
                    ]));
                }
                Ok(call)
            }
            E::Match(..) => self.match_expr(e),
            E::InlineAsm(asm) => self
                .pure_float_asm(asm)?
                .ok_or_else(|| "unsupported inline assembly".into()),
            E::Closure(closure)
                if self.tcx.closure_captures(closure.def_id).is_empty()
                    && matches!(self.check.expr_ty_adjusted(e).kind(), ty::FnPtr(..)) =>
            {
                // Rust coerces a non-capturing closure to a function pointer.
                // Blood function values are first-class, so the literal can be
                // stored and called without capturing or cloning any state.
                self.closure_literal(e, None)
            }
            E::Closure(_) => Err("escaping closure".into()),
            _ => Err(format!(
                "unsupported expression at {}",
                self.tcx
                    .sess
                    .source_map()
                    .span_to_diagnostic_string(e.span.source_callsite())
            )),
        }
    }

    // Keep control-flow temporaries off the recursive expression stack.
    fn conditional_expr(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        match e.kind {
            E::If(cond, yes, no) if let Some(value) = literal_condition(cond) => {
                match (value, no) {
                    (true, _) => self.expr(yes),
                    (false, Some(other)) => self.expr(other),
                    (false, None) => Ok("()".into()),
                }
            }
            // After macro expansion, assert!(ok) is an if with a single
            // panic call. Keep the condition and its effects in place.
            // cfg! and other macro-produced literal conditions make one arm
            // unreachable in Rust itself. Lowering only the live arm is exact
            // and keeps dead intrinsics (asm!, force_eval) out of the output.
            E::If(cond, yes, no) if let Some(value) = self.const_bool(cond) => {
                if value {
                    self.expr(yes)
                } else {
                    match no {
                        Some(no) => self.expr(no),
                        None => Ok("{}".into()),
                    }
                }
            }
            E::If(cond, yes, None)
                if let E::Block(body, None) = yes.kind
                    && body.stmts.is_empty()
                    && let Some(tail) = body.expr
                    && let E::Call(fun, [message]) = tail.kind
                    && let E::Lit(lit) = message.kind
                    && matches!(lit.node, LitKind::Str(..))
                    && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.is_lang_item(id, crate::LangItem::Panic) =>
            {
                Ok(format!("assert !({})", self.expr(cond)?))
            }
            E::If(cond, yes, None) if self.integer_debug_panic(yes) => {
                Ok(format!("assert !({})", self.expr(cond)?))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() =>
            {
                let parsed_ok = match local.pat.kind {
                    PatKind::TupleStruct(ref path, ..) => self
                        .check
                        .qpath_res(path, local.pat.hir_id)
                        .opt_def_id()
                        .is_some_and(|ctor| {
                            self.tcx
                                .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultOk)
                        }),
                    _ => false,
                };
                let subject = if let Some(subject) =
                    self.integer_try_from_unobserved(local.init, local.pat)?
                {
                    subject
                } else if parsed_ok
                    && let Some(parsed) = self.parse_number(local.init)?.or(self.parse_radix(local.init)?)
                {
                    let ok_ty = result_parts(self.tcx, self.check.expr_ty(local.init))
                        .map(|pair| pair.0)
                        .ok_or("parse Result shape")?;
                    let ok = self.ty(ok_ty)?;
                    let payload = self.unique_local(format!(
                        "baParseOk{}",
                        local.init.hir_id.local_id.as_u32()
                    ));
                    format!(
                        "match {parsed} {{ .Some({payload}) => std.Result<{ok}, ()>.Ok({payload}), .None => std.Result<{ok}, ()>.Err(()) }}"
                    )
                } else {
                    self.capture_result(local.init)?
                };
                let pattern = self.arm_pattern(local.pat)?;
                let implicit = self.take_pattern_guards();
                let pattern = if implicit.is_empty() {
                    pattern
                } else {
                    format!("{pattern} if ({})", implicit.join(" && "))
                };
                let yes = self.expr(yes)?;
                let yes = self.rebind_mutable_pattern(local.pat, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && self.is_slice_pattern(local.pat) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                let subject = self.value(local.init)?;
                let Some((pattern, prologue)) = self.slice_pattern_plan(local.pat)? else {
                    return Err("slice pattern".into());
                };
                let yes = self.direct_with_prologue(prologue, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && let Some(key) = self.owned_some_binding(local.pat, local.init) =>
            {
                let subject = self.value(local.init)?;
                let name = self.local_name(key);
                let yes = self.expr(yes)?;
                let yes = self.rebind_mutable_pattern(local.pat, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match move {subject} {{ {name} if {name}.is_some() => {yes}, _ => {no} }}"
                ))
            }
            // if-let with a range-ish pattern carries a guard, which Blood
            // `is` cannot express: same match desugar as the or/tuple forms.
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && (matches!(local.pat.kind, PatKind::Binding(_, _, _, Some(_)))
                        || matches!(local.pat.kind, PatKind::Range(..))
                        || matches!(local.pat.kind, PatKind::Or(parts) if parts.iter().any(|part| matches!(part.kind, PatKind::Range(..))))) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                let subject = self.value(local.init)?;
                let pattern = self.arm_pattern(local.pat)?;
                let implicit = self.take_pattern_guards();
                let pattern = if implicit.is_empty() {
                    pattern
                } else {
                    format!("{pattern} if ({})", implicit.join(" && "))
                };
                let yes = self.expr(yes)?;
                let yes = self.rebind_mutable_pattern(local.pat, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && matches!(local.pat.kind, PatKind::Or(_) | PatKind::Tuple(..)) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                if matches!(local.pat.kind, PatKind::Tuple(..))
                    && self.irrefutable_tuple_pattern(local.pat)
                {
                    return Err("irrefutable tuple condition".into());
                }
                let subject = self.value(local.init)?;
                let mut pattern = self.pattern(local.pat)?;
                let guards = self.take_pattern_guards();
                if !guards.is_empty() {
                    pattern = format!("{pattern} if ({})", guards.join(" && "));
                }
                let yes = self.expr(yes)?;
                let yes = self.rebind_mutable_pattern(local.pat, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, None)
                if let Some(code) = self.conditional_tuple_fold(cond, yes)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let Some(code) = self.directed_next(cond, yes, no, None)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let Some(code) = self.conditional_mutable_chunk(cond, yes, no)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let Some(code) = self.conditional_indexed_loan(cond, yes, no, self.check.expr_ty(e))? =>
            {
                Ok(code)
            }
            E::If(cond, yes, None)
                if let Some(code) = self.generic_hash_bucket(cond, yes)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let Some(code) = self.option_get_mut_writeback(cond, yes, no)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let Some(code) = self.conditional_writeback(cond, yes, no)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && Self::has_mutable_pattern_binding(local.pat) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                let subject = self.value(local.init)?;
                let pattern = self.pattern(local.pat)?;
                if !self.take_pattern_guards().is_empty() {
                    return Err("conditional constant pattern".into());
                }
                let yes = self.expr(yes)?;
                // A fresh Option temporary can transfer an affine
                // payload to a mutable local, with no copy of the item.
                if let Some(payload) = self.some_payload(local.pat)
                    && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = payload.kind
                    && matches!(local.init.kind, E::MethodCall(..))
                    && self.check.expr_adjustments(local.init).is_empty()
                    && self.program.types.option_payload(self.check.expr_ty(local.init))
                        == Some(self.check.pat_ty(payload))
                    && !self.program.types.cloneable_data(self.check.pat_ty(payload))
                    && !self.program.types.borrowed(self.check.pat_ty(payload))
                {
                    let name = self.local_name(key);
                    let yes = Self::prepend_prologue(vec![format!("let {name} = move {name}")], yes);
                    let no = no.map(|e| self.expr(e)).transpose()?.unwrap_or_else(|| "()".into());
                    return Ok(format!("match move {subject} {{ {pattern} => {yes}, .None => {no} }}"));
                }
                let yes = self.rebind_mutable_pattern(local.pat, yes)?;
                let mut code = format!("if {subject} is {pattern} {yes}");
                if let Some(no) = no {
                    code.push_str(&format!(" else {}", self.expr(no)?));
                }
                Ok(code)
            }
            E::If(cond, yes, no) => {
                let condition = self.expr(cond)?;
                // Blood matches an enum field by view. A Rust by-value
                // I/O payload must detach the stored text at this exit.
                let branch = if let E::Let(local) = cond.kind
                    && let PatKind::TupleStruct(_, [payload], _) = local.pat.kind
                    && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = payload.kind
                    && let Some(tail) = crate::program::direct_tail(yes)
                    && self.expr_local(tail) == Some(key)
                    && self.check.expr_ty(tail) == self.check.expr_ty(yes)
                    && self.check.expr_adjustments(tail).is_empty()
                    && self.check.expr_ty(tail).ty_adt_def().is_some_and(|d| crate::types::is_io_error(self.tcx, d.did()))
                {
                    let err = self.expr(tail)?;
                    format!("{{ BaIoError {{ kind: {err}.kind, message: {err}.message.clone() }} }}")
                } else {
                    self.expr(yes)?
                };
                let mut code = format!("if {condition} {branch}");
                if let Some(no) = no {
                    code.push_str(&format!(" else {}", self.expr(no)?));
                }
                Ok(code)
            }
            E::Let(local) => {
                if matches!(local.pat.kind, PatKind::Or(_)) {
                    return Err("conditional alternative pattern".into());
                }
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                // Only the immediate Some(binding) may observe the copied
                // payload. Other patterns still require a representable loan.
                if let Some(key) = self.some_binding(local.pat)
                    && let Some(snapshot) = self.peekable_peek(local.init, None)
                        .or_else(|| self.copied_item_option(local.init))
                {
                    return Ok(format!("{} is .Some({})", snapshot?, self.local_name(key)));
                }
                let pattern = self.pattern(local.pat)?;
                if !self.take_pattern_guards().is_empty() {
                    return Err("conditional constant pattern".into());
                }
                Ok(format!("{} is {}", self.value(local.init)?, pattern))
            }
            E::Loop(b, label, LoopSource::While, _) => {
                let E::If(cond, body, _) = b.expr.ok_or("while condition")?.kind else {
                    return Err("while".into());
                };
                if let Some(code) = self.directed_next(cond, body, None, Some((e.hir_id, label.is_some())))? {
                    return Ok(code);
                }
                if let E::Let(local) = cond.kind
                    && let Some(dissolved) =
                        self.rev_zip_while_next(local, body, e.hir_id, label.is_some())?
                {
                    return Ok(dissolved);
                }
                // `while let binding @ range = ..` — Blood `is` cannot carry a
                // guard or a bare binding, so the loop desugars to the match
                // form, where arm guards exist. The subject still evaluates
                // once per iteration, before the pattern test.
                if let E::Let(local) = cond.kind
                    && result_parts(self.tcx, self.check.expr_ty(local.init)).is_some()
                {
                    let subject = if let Some(subject) =
                        self.integer_try_from_unobserved(local.init, local.pat)?
                    {
                        subject
                    } else {
                        self.capture_result(local.init)?
                    };
                    let pattern = self.arm_pattern(local.pat)?;
                    let implicit = self.take_pattern_guards();
                    let pattern = if implicit.is_empty() {
                        pattern
                    } else {
                        format!("{pattern} if ({})", implicit.join(" && "))
                    };
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = self.rebind_mutable_pattern(local.pat, body)?;
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                if let E::Let(local) = cond.kind
                    && (matches!(local.pat.kind, PatKind::Binding(_, _, _, Some(_)))
                        || matches!(local.pat.kind, PatKind::Range(..))
                        || matches!(local.pat.kind, PatKind::Or(parts) if parts.iter().any(|part| matches!(part.kind, PatKind::Range(..)))))
                {
                    if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                        return Err("conditional Result binding".into());
                    }
                    let subject = self.value(local.init)?;
                    let pattern = self.arm_pattern(local.pat)?;
                    let implicit = self.take_pattern_guards();
                    let pattern = if implicit.is_empty() {
                        pattern
                    } else {
                        format!("{pattern} if ({})", implicit.join(" && "))
                    };
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = self.rebind_mutable_pattern(local.pat, body)?;
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                if let E::Let(local) = cond.kind
                    && matches!(local.pat.kind, PatKind::Tuple(..))
                {
                    if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                        return Err("conditional Result binding".into());
                    }
                    let subject = self.value(local.init)?;
                    let pattern = self.arm_pattern(local.pat)?;
                    let implicit = self.take_pattern_guards();
                    let pattern = if implicit.is_empty() {
                        pattern
                    } else {
                        format!("{pattern} if ({})", implicit.join(" && "))
                    };
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = self.rebind_mutable_pattern(local.pat, body)?;
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                if let E::Let(local) = cond.kind
                    && self.is_slice_pattern(local.pat)
                {
                    if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                        return Err("conditional Result binding".into());
                    }
                    let subject = self.value(local.init)?;
                    let Some((pattern, prologue)) = self.slice_pattern_plan(local.pat)? else {
                        return Err("slice pattern".into());
                    };
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = self.rebind_mutable_pattern(local.pat, body)?;
                    let body = Self::prepend_prologue(prologue, body);
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                if let E::Let(local) = cond.kind
                    && Self::has_mutable_pattern_binding(local.pat)
                {
                    if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                        return Err("conditional Result binding".into());
                    }
                    let subject = self.value(local.init)?;
                    let pattern = self.pattern(local.pat)?;
                    if !self.take_pattern_guards().is_empty() {
                        return Err("conditional constant pattern".into());
                    }
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = self.rebind_mutable_pattern(local.pat, body)?;
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                let condition = self.expr(cond)?;
                let previous = self.while_exit.replace((self.loop_depth + 1, None));
                let body = self.loop_body(e.hir_id, label.is_some(), body);
                let exit = std::mem::replace(&mut self.while_exit, previous);
                let code = format!("while {condition} {}", body?);
                if let Some((_, Some(flag))) = exit {
                    return Ok(block(&[
                        format!("let {flag}: bool = false"),
                        code,
                        format!("if {flag} {{ break }}"),
                    ]));
                }
                Ok(code)
            }
            E::Loop(b, label, LoopSource::Loop, _) => {
                let body = self.loop_block(e.hir_id, label.is_some(), b)?;
                Ok(format!("loop {body}"))
            }
            _ => unreachable!("expected a conditional or loop"),
        }
    }

    fn array_repeat(
        &mut self,
        e: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
        vector_field: bool,
    ) -> Code {
        let ty::Array(item, len) = *self.check.expr_ty(e).kind() else {
            return Err("array repeat type".into());
        };
        let symbolic_len = if let ty::ConstKind::Param(length) = len.kind() {
            Some(type_param_name(length.name, length.index))
        } else {
            None
        };
        let len = crate::types::array_len(self.tcx, len);
        if len.is_none() && symbolic_len.is_none() {
            return Err("array repeat length".into());
        }
        let local_copy = item.ty_adt_def().is_some_and(|def| def.did().is_local())
            && self.program.types.is_copy(item);
        let scalar_projection = item.has_aliases() && self.program.types.sealed_scalar_type(item)
            && self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), item);
        if !(((self.plain_copy_data(item) || local_copy || scalar_projection)
            && !self.program.types.borrowed(item))
            || item.ty_adt_def().is_some_and(|def| {
                self.tcx
                    .is_lang_item(def.did(), crate::LangItem::MaybeUninit)
            }))
        {
            return Err("array repeat element".into());
        }
        let name = self.unique_local(format!("baElement{}", e.hir_id.local_id.as_u32()));
        let init = format!("let {name}: {} = {}", self.ty(item)?, self.direct_value(value)?);
        // Blood requires a positive count for repeat syntax. Rust
        // still evaluates the operand once for a zero-length array.
        let array = if let Some(length) = symbolic_len {
            format!("Vec.filled(BaConst_usize.value<{length}>(), {name})")
        } else if vector_field {
            format!("Vec.filled({}u64, {name})", len.expect("concrete field length"))
        } else if len == Some(0) {
            "[]".into()
        } else if self.program.types.contains_static_text(item) {
            // Blood repeat syntax requires Copy. As in plain_default,
            // bound the number of explicit array elements we generate.
            let len = len.expect("concrete array length");
            if len > 64 {
                return Err("large text array repeat".into());
            }
            let copies = vec![format!("{name}.clone()"); len as usize];
            format!("[{}]", copies.join(", "))
        } else {
            format!("[{name}; {}]", len.expect("concrete array length"))
        };
        Ok(block(&[init, array]))
    }

    // Keep the match lowering temporaries off the recursive expression
    // stack for long operator chains in unoptimized compiler builds.
    fn match_expr(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        if let Some(read) = &self.program.functions[&self.key].indexed_read
            && let Some(op) = &read.keyed
            && op.site == e.hir_id
        {
            return self.keyed_read(op);
        }
        match e.kind {
            E::Match(head, arms, MatchSource::ForLoopDesugar) => self.for_loop(head, arms),
            E::Match(head, _, MatchSource::TryDesugar(_)) => {
                let E::Call(_, [value]) = head.kind else {
                    return Err("try desugaring".into());
                };
                // The desugared head is Try::branch, whose return type is
                // ControlFlow. Check the original operand of `?` instead.
                if let Some(inlined) = self.png_buffer(value)? {
                    return Ok(inlined);
                }
                if let Some(inlined) = self.projected_check(value)? {
                    return Ok(inlined);
                }
                if let Some(inlined) = self.inline_loan_constructor(value)? {
                    return Ok(inlined);
                }
                if self.fmt_target.is_some()
                    && self.fmt_buffer_write(value)
                    && matches!(
                        result_parts(self.tcx, self.check.expr_ty(value)),
                        Some((_, error)) if matches!(
                            error.kind(),
                            ty::Adt(def, _) if matches!(self.tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error")
                        )
                    )
                {
                    // A write into the memory buffer never fails, so `?` is
                    // exactly the writes themselves.
                    return self.expr(value);
                }
                if matches!(value.kind, E::Call(..) | E::MethodCall(..)) {
                    self.raw_results.insert(value.hir_id);
                }
                let ret = match self.closure_output {
                    Some(output) => output,
                    None => normalized_signature(self.tcx, self.key)?.output(),
                };
                let option = |t: Ty<'tcx>| {
                    t.ty_adt_def()
                        .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::Option))
                };
                if option(self.check.expr_ty(value))
                    && option(ret)
                    && (!self.in_closure || self.tail_option_closure || self.closure_output.is_some())
                {
                    let n = e.hir_id.local_id.as_u32();
                    let subject = self.unique_local(format!("baTry{n}"));
                    let payload = self.unique_local(format!("baSome{n}"));
                    return Ok(block(&[
                        format!(
                            "let {subject}: {} = {}",
                            self.ty(self.check.expr_ty(value))?,
                            self.expr(value)?
                        ),
                        format!(
                            "match {subject} {{ .Some({payload}) => {payload}, .None => return .None }}"
                        ),
                    ]));
                }
                let (_, error) =
                    result_parts(self.tcx, self.check.expr_ty(value)).ok_or("non-Result ?")?;
                let operand_value = self.expr_is_value_result(value);
                // Inside a fallible closure value the failure returns from the
                // closure, never through the enclosing function's channel.
                let fallible_closure = self.closure_output
                    .is_some_and(|output| result_parts(self.tcx, output).is_some());
                let enclosing_value = self.program.functions[&self.key].error_value || fallible_closure;
                let ret_error = result_parts(self.tcx, ret).map(|pair| pair.1);
                let same_error = ret_error.map(|pair| self.tcx.erase_and_anonymize_regions(pair))
                    == Some(self.tcx.erase_and_anonymize_regions(error));
                if fallible_closure && !same_error {
                    return Err("implicit error conversion".into());
                }
                if (operand_value || enclosing_value) && same_error {
                    let n = e.hir_id.local_id.as_u32();
                    let subject = self.unique_local(format!("baTry{n}"));
                    let payload = self.unique_local(format!("baTryOk{n}"));
                    let failed = self.unique_local(format!("baTryErr{n}"));
                    if enclosing_value {
                        let operand = if operand_value {
                            self.expr(value)?
                        } else {
                            // Channel callee, value-mode function: capture the
                            // fail channel and unwrap the payload, which is
                            // exactly the error value Rust propagates.
                            self.capture_result(value)?
                        };
                        // Captures are normalized at production, so the
                        // failure payload is the raw error value in both
                        // worlds.
                        let propagated = format!("move {failed}");
                        return Ok(block(&[
                            format!("let {subject} = {operand}"),
                            format!(
                                "match {subject} {{ .Ok({payload}) => {payload}, .Err({failed}) => {{ return .Err({propagated}) }} }}"
                            ),
                        ]));
                    }
                    let wrapper = self.program.functions[&self.key]
                        .error
                        .clone()
                        .ok_or("error value bridge outside Result function")?;
                    let operand = if operand_value {
                        self.expr(value)?
                    } else {
                        self.capture_result(value)?
                    };
                    return Ok(block(&[
                        format!("let {subject} = {operand}"),
                        format!(
                            "match {subject} {{ .Ok({payload}) => {payload}, .Err({failed}) => fail {wrapper} {{ value: {failed} }} }}"
                        ),
                    ]));
                }
                if result_parts(self.tcx, ret)
                    .map(|pair| self.tcx.erase_and_anonymize_regions(pair.1))
                    != Some(self.tcx.erase_and_anonymize_regions(error))
                {
                    if let Some(converted) = self.infallible_mapped_integer(value) {
                        return converted;
                    }
                    // `?` applies From::from to the error before propagating.
                    // When exactly one impl converts the source error into the
                    // function's error type, run it on the failure path alone.
                    let target = result_parts(self.tcx, ret).map(|pair| pair.1);
                    if let Some(target) = target
                        && let Some(converted) = self.error_conversion(value, error, target)?
                    {
                        return Ok(converted);
                    }
                    return Err("implicit error conversion".into());
                }
                // x.map_err(f)? applies the conversion on the failure path
                // alone, then propagates like any other error.
                if let E::MethodCall(segment, receiver, [conversion], _) = value.kind
                    && segment.ident.name.as_str() == "map_err"
                    && result_parts(self.tcx, self.check.expr_ty(receiver)).is_some()
                {
                    return self.map_err_block(value, receiver, conversion);
                }
                let code = self.expr(value)?;
                if self.std_results.contains(&value.hir_id) {
                    let wrapper = self.program.functions[&self.key]
                        .error
                        .clone()
                        .ok_or("error value bridge outside Result function")?;
                    return Ok(self.raise_stored(code, &wrapper));
                }
                Ok(code)
            }
            E::Match(head, arms, MatchSource::Normal)
                if self.fmt_target.is_some()
                    && arms.len() == 2
                    && matches!(
                        result_parts(self.tcx, self.check.expr_ty(head)),
                        Some((_, error)) if matches!(
                            error.kind(),
                            ty::Adt(def, _) if matches!(
                                self.tcx.def_path_str(def.did()).as_str(),
                                "core::fmt::Error" | "std::fmt::Error"
                            )
                        )
                    )
                    && self.plain_propagation_match(arms) =>
            {
                // In the append-only formatting model a fmt::Error value is
                // unreachable, so manual error propagation is exactly the Ok
                // payload. This is the same infallibility rule used for the
                // compiler-generated try desugaring above.
                self.expr(head)
            }
            E::Match(head, arms, MatchSource::Normal)
                if arms.len() == 2
                    && result_parts(self.tcx, self.check.expr_ty(head)).is_some()
                    && self.plain_propagation_match(arms)
                    && let E::MethodCall(segment, receiver, [conversion], _) = head.kind
                    && segment.ident.name.as_str() == "map_err"
                    && result_parts(self.tcx, self.check.expr_ty(receiver)).is_some() =>
            {
                // serde's tri!(x.map_err(f)): the manual match propagates the
                // converted error unchanged, which is exactly map_err in a
                // propagation position.
                self.map_err_block(head, receiver, conversion)
            }
            E::Match(head, arms, MatchSource::Normal) => {
                if let Some((source, ctor)) = self.native_slice_fallback(e, head, arms) {
                    return self.native_slice_snapshot(source, ctor);
                }
                if let Some((input, element)) = self.pod_vec_match(head, arms) {
                    if element == self.tcx.types.u8 {
                        return self.value(input);
                    }
                    let source = self.expr(input)?;
                    return self.pod_bytes(format!("({source})[..]"), element);
                }
                if let Some(code) = self.cow_payload_match(e, head, arms)? {
                    return Ok(code);
                }
                let subject = self.check.expr_ty(head);
                if let E::Call(callee, _) = head.kind
                    && matches!(self.check.expr_ty(callee).peel_refs().kind(), ty::Param(_))
                    && let Some((_, error)) = result_parts(self.tcx, subject)
                    && matches!(error.kind(), ty::Param(_))
                    && let Some((ok, _)) = result_parts(self.tcx, self.check.expr_ty(
                        self.tcx.hir_body_owned_by(self.id.expect_local()).value))
                    && result_parts(self.tcx, ok).is_some_and(|(_, nested)| nested == error)
                    && arms.iter().any(|arm| matches!(arm.body.kind, E::Ret(Some(_))))
                {
                    return Err("generic callback error escapes through nested Result".into());
                }
                if self.program.functions[&self.key].shared_view_input.is_some()
                    && crate::types::shared_slice(self.check.expr_ty_adjusted(e))
                    && subject.peel_refs().ty_adt_def().is_some_and(|def| def.is_enum())
                    && arms.iter().any(|arm| matches!(arm.body.peel_borrows().kind, E::Array([])))
                    && arms.iter().any(|arm| matches!(self.check.expr_ty(arm.body).peel_refs().kind(), ty::Array(..))
                        || self.program.types.vec_element(self.check.expr_ty(arm.body).peel_refs()).is_some())
                {
                    return Err("slice escapes through copied enum storage".into());
                }
                // A unit pattern covers every possible value. Blood rejects
                // a following fallback even if rustc only warns about it.
                if self.check.expr_ty(head).is_unit()
                    && arms.len() > 1
                    && arms[0].guard.is_none()
                    && matches!(arms[0].pat.kind, PatKind::Tuple([], _))
                {
                    return Err("unreachable unit match fallback".into());
                }
                let arms = self.reachable_enum_arms(head, arms);
                if let Some(code) = self.option_pair_comparison(head, arms)? {
                    return Ok(code);
                }
                if let Some(code) = self.nested_option_take(head, arms)? {
                    return Ok(code);
                }
                if let [none, some] = arms
                    && none.guard.is_none() && some.guard.is_none()
                    && self.none_pattern(none.pat)
                    && let Some(key) = self.some_binding(some.pat)
                    && let Some((binding, item)) = self.program.functions[&self.key].array_state
                    && binding == key
                    && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = head.kind
                    && self.local_field_place(place)
                    && let Some(payload) = self.program.types.option_payload(self.check.expr_ty(place))
                    && !self.program.types.borrowed(payload)
                    && let ty::Ref(_, inner, hir::Mutability::Mut) = *self.check.node_type(key).kind()
                    && inner == payload
                {
                    self.method_witnesses.push((
                        rustc_span::Symbol::intern("Copy"), self.tcx.mk_args(&[item.into()]),
                    ));
                    let owner = self.expr(place)?;
                    return self.conditional_payload(key, &owner, None, some.body, Some(none.body), None);
                }
                if let Some(code) = self.finite_partition(head, arms) {
                    return code;
                }
                if self.check.expr_ty(e).is_unit()
                    && let Some(code) = self.slice_end_match(head, arms)?
                {
                    return Ok(code);
                }
                if arms.is_empty() {
                    return Err("match without arms".into());
                }
                if let Some(assertion) = self.assert_macro_comparison(head, arms)? {
                    return Ok(assertion);
                }
                // A whole-value `ref mut` binding in the fallback arm of an
                // Option match is an alias of the scrutinee place, not a copy.
                // When the arm only invokes mutable methods through that alias
                // or assigns through its dereference, lower the two arms as a
                // discriminant test and keep the alias pointed at the original
                // place. Unlike copy/writeback this preserves the state even
                // when a later iterator call panics or fails.
                if let [none_arm, alias_arm] = arms
                    && none_arm.guard.is_none()
                    && alias_arm.guard.is_none()
                    && let PatKind::Expr(none_pat) = none_arm.pat.kind
                    && let PatExprKind::Path(ref none_path) = none_pat.kind
                    && let Some(none_ctor) = self
                        .check
                        .qpath_res(none_path, none_pat.hir_id)
                        .opt_def_id()
                    && self
                        .tcx
                        .is_lang_item(self.tcx.parent(none_ctor), crate::LangItem::OptionNone)
                    && let PatKind::Binding(hir::BindingMode::REF_MUT, key, _, None) =
                        alias_arm.pat.kind
                    && {
                        let mut scan = OptionRefMutAliasScan {
                            key,
                            violation: false,
                        };
                        <OptionRefMutAliasScan as intravisit::Visitor>::visit_expr(
                            &mut scan,
                            alias_arm.body,
                        );
                        !scan.violation
                    }
                    && {
                        let mut place = head;
                        while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                            place = inner;
                        }
                        let mut simple =
                            matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
                        while let E::Field(base, _) = place.kind {
                            place = base;
                            while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                                place = inner;
                            }
                            simple = matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
                        }
                        simple
                            && matches!(self.check.expr_ty(head).peel_refs().kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
                    }
                {
                    let place = self.expr(head)?;
                    let serial = alias_arm.pat.hir_id.local_id.as_u32();
                    let present = self.unique_local(format!("baSlotPresent{serial}"));
                    let saved = self.bindings.insert(key, place.clone());
                    let lowered = (|| {
                        let some = self.direct_value(alias_arm.body)?;
                        let none = self.direct_value(none_arm.body)?;
                        Ok::<_, String>((some, none))
                    })();
                    match saved {
                        Some(previous) => {
                            self.bindings.insert(key, previous);
                        }
                        None => {
                            self.bindings.remove(&key);
                        }
                    }
                    let (some, none) = lowered?;
                    return Ok(block(&[
                        format!(
                            "let {present}: bool = match {place} {{ .Some(_) => true, .None => false }}"
                        ),
                        format!("if {present} {{ {some} }} else {{ {none} }}"),
                    ]));
                }
                fn unconditional_fallback(pat: &hir::Pat<'_>) -> bool {
                    match pat.kind {
                        PatKind::Wild | PatKind::Binding(_, _, _, None) => true,
                        PatKind::Or(parts) => parts.iter().any(unconditional_fallback),
                        _ => false,
                    }
                }
                fn rangeish(pat: &hir::Pat<'_>) -> bool {
                    match pat.kind {
                        PatKind::Range(..) => true,
                        PatKind::Or(parts) => parts.iter().any(rangeish),
                        PatKind::Binding(_, _, _, Some(sub)) => rangeish(sub),
                        _ => false,
                    }
                }
                let range_without_fallback = arms.iter().any(|arm| rangeish(arm.pat))
                    && !arms.iter().any(|arm| {
                        arm.guard.is_none() && unconditional_fallback(arm.pat)
                    });
                if range_without_fallback {
                    let scrutinee = self.check.expr_ty(head).peel_refs();
                    if !(scrutinee.is_integral() || scrutinee.is_char()) {
                        return Err("range match without fallback".into());
                    }
                }
                let parts = result_parts(self.tcx, self.check.expr_ty(head));
                let result = parts.is_some();
                let option_error = parts.is_some_and(|(_, err)| {
                    err.ty_adt_def().is_some_and(|def| {
                        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    })
                });
                let error_payload_unused = result
                    && arms.iter().all(|arm| match arm.pat.kind {
                        PatKind::Wild => true,
                        PatKind::TupleStruct(ref path, fields, _) => {
                            let Some(ctor) = self
                                .check
                                .qpath_res(path, arm.pat.hir_id)
                                .opt_def_id()
                            else {
                                return false;
                            };
                            if self
                                .tcx
                                .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultErr)
                            {
                                matches!(fields, [inner]
                                    if matches!(inner.kind, PatKind::Wild)
                                        || self.pattern_unused_in_arm(inner, arm))
                            } else {
                                self.tcx
                                    .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultOk)
                            }
                        }
                        _ => false,
                    });
                let parsed_result = if error_payload_unused {
                    self.parse_number(head)?
                        .or(self.parse_radix(head)?)
                        .or(self.utf8_text(head)?)
                } else {
                    None
                };
                let loan_match = if result {
                    None
                } else {
                    self.mutable_loan_match(head)?
                };
                // A guard or destructuring pattern would see the storage pair
                // before loan_arm has bound the projected value.
                if let Some((loan, _, _, _)) = &loan_match
                    && matches!(loan.kind, crate::program::LoanProjectionKind::MapValue(_)
                        | crate::program::LoanProjectionKind::EnumVariantIndexed(..)
                        | crate::program::LoanProjectionKind::EnumVariantKeyed(..)
                        | crate::program::LoanProjectionKind::EnumVariantKeyedInsert(..))
                    && arms.iter().any(|arm| {
                        arm.guard.is_some()
                            || !(matches!(arm.pat.kind, PatKind::Wild)
                                || self.none_pattern(arm.pat)
                                || self.some_binding(arm.pat).is_some()
                                || (matches!(loan.kind, crate::program::LoanProjectionKind::EnumVariantIndexed(..)
                                    | crate::program::LoanProjectionKind::EnumVariantKeyed(..))
                                    && matches!(arm.pat.kind, PatKind::TupleStruct(_, [inner], _) if matches!(inner.kind, PatKind::Wild))))
                    })
                {
                    return Err(match loan.kind {
                        crate::program::LoanProjectionKind::EnumVariantIndexed(..) => "unsupported indexed loan pattern",
                        _ => "unsupported map loan pattern",
                    }.into());
                }
                let pair = self.paired_enum_subject(head);
                let subject = if let Some((left, right)) = pair {
                    if !self.check.expr_ty(e).is_unit() {
                        return Err("paired enum result".into());
                    }
                    format!(
                        "(({}).clone(), ({}).clone())",
                        self.expr(left)?,
                        self.expr(right)?
                    )
                } else if let Some(parsed) = parsed_result {
                    let ok_ty = result_parts(self.tcx, self.check.expr_ty(head))
                        .map(|pair| pair.0)
                        .ok_or("parse Result shape")?;
                    let ok = self.ty(ok_ty)?;
                    let payload = self.unique_local(format!(
                        "baParseOk{}",
                        head.hir_id.local_id.as_u32()
                    ));
                    format!(
                        "match {parsed} {{ .Some({payload}) => std.Result<{ok}, ()>.Ok({payload}), .None => std.Result<{ok}, ()>.Err(()) }}"
                    )
                } else if result {
                    self.capture_result(head)?
                } else if let Some((_, _, _, subject)) = &loan_match {
                    subject.clone()
                } else {
                    let code = self.value(head)?;
                    if self.reused_snapshot_match_scrutinee(head, arms) {
                        // Matching an owned value moves it in Rust. Snapshot
                        // data has no destructor or interior mutability, so a
                        // structural copy preserves that behavior while still
                        // leaving the original available to fallback arms that
                        // inspect it after non-moving patterns.
                        format!("({code}).clone()")
                    } else {
                        code
                    }
                };
                // A failed guard can return the entire Option from next.
                // Borrow it for the predicate, then move it to the fallback
                // only after that borrow ends. The guard may call FnMut.
                if !result && loan_match.is_none()
                    && let [guarded, fallback] = arms
                    && let Some(guard) = guarded.guard
                    && matches!(guard.kind, E::Call(..))
                    && let Some(key) = self.some_binding(guarded.pat)
                    && fallback.guard.is_none()
                    && let PatKind::Binding(hir::BindingMode::NONE, whole, _, None) = fallback.pat.kind
                    && self.iterator_method(head, "next")
                    && let Some(payload) = self.program.types.option_payload(self.check.expr_ty(head))
                    && !self.program.types.borrowed(payload)
                    && self.check.node_type(key) == payload
                {
                    let mut scan = KeyUseScan { check: &self.check, key, found: false };
                    intravisit::Visitor::visit_expr(&mut scan, guarded.body);
                    if !scan.found {
                        let value = self.local_name(whole);
                        let item = self.local_name(key);
                        let passed = self.unique_local(format!("baPass{}", guard.hir_id.local_id.as_u32()));
                        let test = self.expr(guard)?;
                        let yes = self.direct_value(guarded.body)?;
                        let no = self.direct_value(fallback.body)?;
                        return Ok(block(&[
                            format!("let {value} = {subject}"),
                            format!("let {passed} = match {value} {{ .Some({item}) => {test}, .None => false }}"),
                            format!("if {passed} {{ {yes} }} else {{ {no} }}"),
                        ]));
                    }
                }
                if !result
                    && let [guarded, fallback] = arms
                    && let Some(guard) = guarded.guard
                    && !matches!(guard.kind, E::Let(_))
                    && let PatKind::Binding(
                        hir::BindingMode::NONE | hir::BindingMode::REF,
                        key,
                        _,
                        None,
                    ) = guarded.pat.kind
                    && matches!(fallback.pat.kind, PatKind::Wild)
                    && fallback.guard.is_none()
                    && self.program.types.cloneable_data(self.check.expr_ty(head))
                {
                    // Blood match guards must be pure reads. A whole-value
                    // binding always matches, so its guard can be evaluated in
                    // an ordinary boolean local after the scrutinee and before
                    // either arm. This keeps effectful comparisons in source
                    // order without changing which arm body runs.
                    let serial = guarded.pat.hir_id.local_id.as_u32();
                    let subject_name = self.unique_local(format!("baGuardSubject{serial}"));
                    let guard_name = self.unique_local(format!("baGuard{serial}"));
                    let subject_ty = self.ty(self.check.expr_ty(head))?;
                    let saved = self.bindings.insert(key, subject_name.clone());
                    let lowered = (|| {
                        let guard_value = self.expr(guard)?;
                        let yes = self.direct_value(guarded.body)?;
                        let no = self.direct_value(fallback.body)?;
                        Ok::<_, String>(block(&[
                            format!("let {subject_name}: {subject_ty} = {subject}"),
                            format!("let {guard_name}: bool = {guard_value}"),
                            format!("if {guard_name} {{ {yes} }} else {{ {no} }}"),
                        ]))
                    })();
                    match saved {
                        Some(previous) => {
                            self.bindings.insert(key, previous);
                        }
                        None => {
                            self.bindings.remove(&key);
                        }
                    }
                    return lowered;
                }
                if !result && loan_match.is_none() && self.check.expr_ty(e).is_unit()
                    && let Some(code) = self.guarded_unit_match(head, arms, &subject)?
                {
                    return Ok(code);
                }
                let owned_some = match arms {
                    [first, fallback] if first.guard.is_none()
                        && fallback.guard.is_none()
                        && (matches!(fallback.pat.kind, PatKind::Wild)
                            || self.none_pattern(fallback.pat)) =>
                    {
                        self.owned_some_binding(first.pat, head)
                    }
                    _ => None,
                };
                let hoist_at = !result && owned_some.is_none()
                    && arms.iter().any(|arm| Self::has_structural_at(arm.pat));
                let hoisted = if hoist_at {
                    let name =
                        self.unique_local(format!("baAtSubj{}", head.hir_id.local_id.as_u32()));
                    let is_ref = self.check.expr_ty(head).is_ref();
                    Some((name, is_ref))
                } else {
                    None
                };
                let move_payload = self.slice_payload_match(head, arms)
                    || self.owned_payload_match(head, arms);
                let error_owner = self.owned_error_match(e, head, arms);
                let split_at = hoisted.is_some() && self.owned_error_at_match(e, head, arms);
                let mut case_starts = Vec::new();
                let mut cases = Vec::new();
                let mut guarded_arm = None;
                let mut shared_guard_binding = None;
                for (index, arm) in arms.iter().enumerate() {
                    case_starts.push(cases.len());
                    let mut destructured_error = None;
                    if result && let PatKind::TupleStruct(ref path, [inner], _) = arm.pat.kind {
                        let ctor = self
                            .check
                            .qpath_res(path, arm.pat.hir_id)
                            .opt_def_id()
                            .ok_or("Result pattern")?;
                        if self
                            .tcx
                            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultErr)
                        {
                            match inner.kind {
                                PatKind::Binding(
                                    hir::BindingMode::NONE | hir::BindingMode::REF,
                                    key,
                                    _,
                                    None,
                                ) => {
                                    // Generated matches do not move the
                                    // scrutinee merely to inspect it, so a
                                    // by-ref payload binding is the same
                                    // immutable value in Blood. Custom-drop
                                    // payloads whose drop timing or aliasing
                                    // would expose the difference are rejected
                                    // by MIR drop validation instead.
                                    self.bindings.insert(key, self.local_name(key));
                                }
                                PatKind::Wild => (),
                                PatKind::TupleStruct(_, [field], _)
                                    if self
                                        .check
                                        .pat_ty(inner)
                                        .ty_adt_def()
                                        .is_some_and(|def| def.is_struct()) =>
                                {
                                    let outer = self.unique_local(format!(
                                        "baErr{}",
                                        arm.pat.hir_id.local_id.as_u32()
                                    ));
                                    match field.kind {
                                        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => {
                                            self.bindings.insert(key, format!("{outer}.field0"));
                                        }
                                        PatKind::Wild => (),
                                        _ => return Err("destructured error".into()),
                                    }
                                    destructured_error = Some(format!(".Err({outer})"));
                                }
                                PatKind::Tuple(fields, rest)
                                    if rest.as_opt_usize().is_none()
                                        && matches!(
                                            self.check.pat_ty(inner).kind(),
                                            ty::Tuple(types) if types.len() == fields.len()
                                        ) =>
                                {
                                    let outer = self.unique_local(format!(
                                        "baErr{}",
                                        arm.pat.hir_id.local_id.as_u32()
                                    ));
                                    for (field_index, field) in fields.iter().enumerate() {
                                        match field.kind {
                                            PatKind::Binding(
                                                hir::BindingMode::NONE,
                                                key,
                                                _,
                                                None,
                                            ) => {
                                                self.bindings.insert(
                                                    key,
                                                    format!("{outer}.{field_index}"),
                                                );
                                            }
                                            PatKind::Wild => (),
                                            _ => return Err("destructured error".into()),
                                        }
                                    }
                                    destructured_error = Some(format!(".Err({outer})"));
                                }
                                // A unit struct constructor (e.g. fmt::Error) matches
                                // every value of its type and binds no fields.
                                PatKind::Expr(pat)
                                    if let hir::PatExprKind::Path(ref path) = pat.kind
                                        && let Res::Def(DefKind::Ctor(..), ctor) =
                                            self.check.qpath_res(path, pat.hir_id)
                                        && let Some(def) = self.check.pat_ty(inner).ty_adt_def()
                                        && def.did() == self.tcx.parent(ctor)
                                        && def.is_struct() && def.non_enum_variant().fields.is_empty()
                                        && !def.has_dtor(self.tcx) =>
                                {
                                    destructured_error = Some(".Err(_)".to_string());
                                }
                                PatKind::Expr(_) if self.check.pat_ty(inner).is_integral() => (),
                                PatKind::TupleStruct(..) if arm.guard.is_none()
                                    && self.reader_error_pattern(head, inner) => (),
                                _ if option_error && arm.guard.is_none()
                                    && (self.none_pattern(inner) || self.some_binding(inner).is_some()) => (),
                                _ => return Err("destructured error".into()),
                            }
                        }
                    } else if result && !matches!(arm.pat.kind, PatKind::Wild) {
                        return Err("Result pattern".into());
                    }
                    if let Some((loan, owner_root, owner_place, _)) = &loan_match
                        && arm.guard.is_none()
                        && let Some(key) = self.some_binding(arm.pat)
                    {
                        let binding = self.local_name(key);
                        let body = self.loan_arm(&loan.kind, *owner_root, key, arm.body, self.check.expr_ty(e))?;
                        let mut setup = Vec::new();
                        let writeback = self.loan_writeback_place(owner_place, loan, &binding, head, &mut setup)?;
                        let body = if writeback.is_empty() {
                            body
                        } else {
                            setup.push(format!("defer {writeback}"));
                            setup.push(body);
                            block(&setup)
                        };
                        cases.push(format!(".Some({binding}) => {body}"));
                        continue;
                    }
                    if let Some(writeback) =
                        self.struct_variant_writeback(head, arm, self.check.expr_ty(e))
                    {
                        let outer = if matches!(writeback.place.kind, E::Path(_)) {
                            self.bindings
                                .get(&writeback.scrut)
                                .cloned()
                                .unwrap_or_else(|| self.local_name(writeback.scrut))
                        } else {
                            self.exclusive_place(writeback.place, &mut Vec::new())?
                                .ok_or("unstable match owner")?
                        };
                        let saved: Vec<_> = writeback
                            .fields
                            .iter()
                            .filter_map(|field| {
                                field.key.map(|key| {
                                    (key, self.bindings.insert(key, field.copy.clone()))
                                })
                            })
                            .collect();
                        let lowered = (|| {
                            let enum_ty = self.ty(self.check.expr_ty(head).peel_refs())?;
                            let mut lines = Vec::new();
                            for field in &writeback.fields {
                                lines.push(format!(
                                    "let {} = ({}).clone()",
                                    field.copy, field.source
                                ));
                            }
                            let reconstruction = writeback
                                .fields
                                .iter()
                                .map(|field| format!("{}: {}", field.name, field.copy))
                                .collect::<Vec<_>>()
                                .join(", ");
                            let store = format!("{outer} = {enum_ty}.{} {{ {reconstruction} }}", writeback.variant);
                            if writeback.replacements.is_empty() {
                                lines.push(format!("defer {store}"));
                            } else {
                                let changed = self.unique_local("baReplaced".into());
                                for site in writeback.replacements {
                                    self.payload_stores.insert(site, format!("{changed} = true"));
                                }
                                lines.push(format!("let {changed} = false"));
                                lines.push(format!("defer {{ if !{changed} {{ {store} }} }}"));
                            }
                            if let E::Block(arm_block, None) = arm.body.kind {
                                lines.extend(self.statement_lines(arm_block)?);
                                match arm_block.expr {
                                    Some(tail) if self.check.expr_ty(tail).is_unit() => {
                                        lines.push(self.expr(tail)?);
                                    }
                                    Some(tail) => lines.push(self.direct_value(tail)?),
                                    None => {}
                                }
                            } else if self.check.expr_ty(arm.body).is_unit() {
                                lines.push(self.expr(arm.body)?);
                            } else {
                                lines.push(self.direct_value(arm.body)?);
                            }
                            Ok::<_, String>(block(&lines))
                        })();
                        for (key, previous) in saved {
                            match previous {
                                Some(previous) => {
                                    self.bindings.insert(key, previous);
                                }
                                None => {
                                    self.bindings.remove(&key);
                                }
                            }
                        }
                        let body = lowered?;
                        let pattern_fields = writeback
                            .fields
                            .iter()
                            .map(|field| format!("{}: {}", field.name, field.source))
                            .collect::<Vec<_>>()
                            .join(", ");
                        cases.push(format!(
                            ".{} {{ {pattern_fields} }} => {body}",
                            writeback.variant
                        ));
                        continue;
                    }
                    let (owner, pat, peer) = if let Some((left, _)) = pair {
                        let (dst, src) = self
                            .paired_enum_patterns(arm)
                            .ok_or("paired enum pattern")?;
                        let peer = self.pattern(src)?;
                        if let PatKind::Binding(_, key, ..) = dst.kind {
                            let body = self.paired_enum_replacement(left, key, arm.body)?;
                            cases.push(format!("(_, {peer}) => {body}"));
                            continue;
                        }
                        (left, dst, Some(peer))
                    } else {
                        (head, arm.pat, None)
                    };
                    if move_payload
                        && let PatKind::TupleStruct(ref path, [inner], _) = pat.kind
                        && matches!(inner.kind, PatKind::Wild)
                    {
                        let ctor = self.check.qpath_res(path, pat.hir_id).opt_def_id().ok_or("enum constructor")?;
                        let variant = ident(self.tcx.item_name(self.tcx.parent(ctor)));
                        let enum_ty = self.ty(self.check.expr_ty(head).peel_refs())?;
                        let keep = self.unique_local(format!("baKeep{index}"));
                        cases.push(format!(
                            ".{variant} {{ field0: {keep} }} => {{ {subject} = {enum_ty}.{variant} {{ field0: move {keep} }} }}"
                        ));
                        continue;
                    }
                    if peer.is_none() && !move_payload
                        && let Some(pattern) = self.payload_clone_pattern(owner, arm)
                    {
                        let body = self.direct_value(arm.body)?;
                        cases.push(format!("{pattern} => {body}"));
                        continue;
                    }
                    if peer.is_none() && !move_payload
                        && let Some(case) = self.replace_payload_arm(owner, arm)?
                    {
                        cases.push(case);
                        continue;
                    }
                    if let Some(writeback) = self.refmut_writeback(owner, pat, arm) {
                        if peer.is_some()
                            && !(self.direct_payload(owner, writeback.key)
                                && matches!(arm.body.kind, E::MethodCall(_, receiver, ..)
                                if self.expr_local(receiver) == Some(writeback.key)))
                        {
                            return Err("paired enum forwarding".into());
                        }
                        let serial = arm.pat.hir_id.local_id.as_u32();
                        let source = self.unique_local(format!("baWsrc{serial}"));
                        let copy = self.unique_local(format!("baWcopy{serial}"));
                        let outer = if matches!(writeback.place.kind, E::Path(_)) {
                            self.bindings
                                .get(&writeback.scrut)
                                .cloned()
                                .unwrap_or_else(|| self.local_name(writeback.scrut))
                        } else {
                            self.exclusive_place(writeback.place, &mut Vec::new())?
                                .ok_or("unstable match owner")?
                        };
                        let saved = self.bindings.insert(writeback.key, copy.clone());
                        let lowered = (|| {
                            let enum_ty = self.ty(self.check.expr_ty(owner).peel_refs())?;
                            let mut lines = if move_payload {
                                vec![format!("let {copy} = move {source}")]
                            } else {
                                vec![format!("let {copy} = ({source}).clone()")]
                            };
                            if let Some(assignments) = writeback.assignments {
                                self.register_payload_stores(
                                    assignments,
                                    &outer,
                                    &enum_ty,
                                    &writeback.variant,
                                    &copy,
                                );
                            } else {
                                let transfer = if move_payload { "move " } else { "" };
                                lines.push(format!(
                                    "defer {outer} = {enum_ty}.{} {{ field0: {transfer}{copy} }}",
                                    writeback.variant
                                ));
                            }
                            if let E::Block(arm_block, None) = arm.body.kind {
                                lines.extend(self.statement_lines(arm_block)?);
                                match arm_block.expr {
                                    Some(tail) if self.check.expr_ty(tail).is_unit() => {
                                        lines.push(self.expr(tail)?);
                                    }
                                    Some(tail) => lines.push(self.direct_value(tail)?),
                                    None => {}
                                }
                            } else if self.check.expr_ty(arm.body).is_unit() {
                                lines.push(self.expr(arm.body)?);
                            } else {
                                lines.push(self.direct_value(arm.body)?);
                            }
                            Ok::<_, String>(block(&lines))
                        })();
                        match saved {
                            Some(previous) => {
                                self.bindings.insert(writeback.key, previous);
                            }
                            None => {
                                self.bindings.remove(&writeback.key);
                            }
                        }
                        let body = lowered?;
                        let pattern = format!(".{} {{ field0: {source} }}", writeback.variant);
                        let pattern = match peer {
                            Some(peer) => format!("({pattern}, {peer})"),
                            None => pattern,
                        };
                        cases.push(format!("{pattern} => {body}"));
                        continue;
                    }
                    if pair.is_some() {
                        return Err("paired enum payload".into());
                    }
                    let slice_plan = self.slice_pattern_plan(arm.pat)?;
                    // In a moved tuple of Results, Blood treats a payload
                    // bound in different tuple slots of one or-pattern as
                    // borrowed. Separate unguarded cases consume one slot
                    // and keep Rust's left-to-right priority on overlap.
                    let mut separate_cases = None;
                    if let PatKind::Or(alternatives) = arm.pat.kind
                        && arm.guard.is_none()
                        && guarded_arm.is_none()
                        && self.pattern_moves_value(arm.pat)
                        && self.temporary_match_subject(head)
                        && let ty::Tuple(items) = self.check.expr_ty(head).kind()
                        && items.iter().all(|ty| result_parts(self.tcx, ty).is_some())
                        && alternatives.iter().all(|part| matches!(part.kind, PatKind::Tuple(..)))
                        && !Self::has_structural_at(arm.pat)
                    {
                        separate_cases = Some(self.alternative_patterns(alternatives)?);
                    }
                    let mut pattern = match destructured_error {
                        None if separate_cases.is_some() => String::new(),
                        Some(pattern) => pattern,
                        None if index == 0 && owned_some.is_some() => {
                            let name = self.local_name(owned_some.unwrap());
                            format!("{name} if {name}.is_some()")
                        }
                        // The first arm owns the whole Option and tests is_some().
                        // Its only possible fallthrough is None.
                        None if owned_some.is_some() => "_".into(),
                        None => match slice_plan.as_ref() {
                            Some((pattern, _)) => pattern.clone(),
                            None => {
                                if Self::has_structural_at(arm.pat) {
                                    self.at_subject.replace(hoisted.clone());
                                }
                                self.arm_pattern(arm.pat)?
                            }
                        },
                    };
                    let mutable_rebinds = self.mutable_pattern_rebinds(arm.pat)?;
                    if arm.guard.is_some() && !mutable_rebinds.is_empty() {
                        return Err("mutable pattern guard".into());
                    }
                    let at_prologues = self.at_prologues.take();
                    let implicit_guards = self.take_pattern_guards();
                    // Generated names mark patterns that already have a guard.
                    let mut has_guard = pattern.starts_with("ba") && pattern.contains(" if ");
                    if !implicit_guards.is_empty() {
                        let joint = if has_guard { "&&" } else { "if" };
                        pattern = format!("{pattern} {joint} ({})", implicit_guards.join(" && "));
                        has_guard = true;
                    }
                    let mut arm_condition = None;
                    if let Some(guard) = arm.guard {
                        if matches!(guard.kind, E::Let(_)) {
                            return Err("match guard".into());
                        }
                        // Blood requires read-only guards. A call can mutate
                        // through an implicit reborrow, even without an assignment.
                        if range_without_fallback {
                            let mut scan = EffectScan::new(&self.check);
                            intravisit::Visitor::visit_expr(&mut scan, guard);
                            if scan.effects {
                                return Err("effectful range match guard".into());
                            }
                        }
                        let joint = if has_guard { "&&" } else { "if" };
                        let effects_before = self.guard_effects;
                        let guard = self.expr(guard)?;
                        let guard = match &slice_plan {
                            Some((_, prologue)) if !prologue.is_empty() => {
                                Self::prepend_prologue(prologue.clone(), guard)
                            }
                            _ if !at_prologues.is_empty() => {
                                Self::prepend_prologue(at_prologues.clone(), guard)
                            }
                            _ => guard,
                        };
                        // Blood guards cannot run arbitrary blocks. A final
                        // string literal followed by an unconditional wildcard
                        // can test its guard inside the catch-all arm instead.
                        // A single literal has no bindings or backtracking.
                        if crate::types::shared_str(self.check.expr_ty(head))
                            && let [fallback] = &arms[index + 1..]
                            && fallback.guard.is_none()
                            && matches!(fallback.pat.kind, PatKind::Wild)
                            && let PatKind::Expr(p) = arm.pat.kind
                            && let PatExprKind::Lit { ref lit, .. } = p.kind
                            && matches!(lit.node, LitKind::Str(..))
                        {
                            let serial = arm.pat.hir_id.local_id.as_u32();
                            let name = self.unique_local(format!("baGuardText{serial}"));
                            arm_condition = Some((format!(
                                "{name} => if {name} == {pattern} && ({guard})"
                            ), false));
                        } else if !has_guard
                            && arms.len() == 2 && index == 0
                            && arms[1].guard.is_none()
                            && matches!(arms[1].pat.kind, PatKind::Wild)
                            && matches!(arms[1].body.kind, E::Path(_) | E::Lit(_))
                            && self.some_binding(arm.pat).is_some()
                            && let ty::Adt(def, args) = self.check.expr_ty(head).kind()
                            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                            && args.type_at(0).is_integral()
                        {
                            // Evaluate a possibly effectful guard only after
                            // matching Some. The simple wildcard fallback is
                            // shared by None and a failed guard.
                            arm_condition = Some((format!("{pattern} => if ({guard})"), true));
                        } else if !has_guard
                            && index + 1 < arms.len()
                            && arms[index + 1].guard.is_none()
                            && let Some((left_key, right_key)) =
                                self.same_constructor_bindings(arm.pat, arms[index + 1].pat)
                        {
                            // When the next arm repeats this constructor, a
                            // failed guard selects exactly the same values as
                            // that arm. Evaluate the guard inside the first
                            // arm and join the second body in its else branch;
                            // the payload is moved on only one of the two paths.
                            shared_guard_binding = Some((index + 1, left_key, right_key));
                            arm_condition = Some((format!("{pattern} => if ({guard})"), false));
                        } else {
                            // Blood guards permit pure reads only. The cases above
                            // evaluate the guard as an ordinary if expression.
                            if self.guard_effects != effects_before {
                                return Err("match guard".into());
                            }
                            pattern = format!("{pattern} {joint} ({guard})");
                        }
                    }
                    // A bare integer literal arm in an integral match keeps
                    // its type suffix: inside comparisons and other opaque
                    // contexts Blood cannot infer the literal through the
                    // match, and the suffix never changes the value.
                    let match_ty = self.check.expr_ty(e);
                    let integral_suffix = match match_ty.kind() {
                        ty::Int(kind) => Some(match kind {
                            ty::IntTy::I8 => "i8",
                            ty::IntTy::I16 => "i16",
                            ty::IntTy::I32 => "i32",
                            ty::IntTy::I64 | ty::IntTy::Isize => "i64",
                            ty::IntTy::I128 => "i128",
                        }),
                        ty::Uint(kind) => Some(match kind {
                            ty::UintTy::U8 => "u8",
                            ty::UintTy::U16 => "u16",
                            ty::UintTy::U32 => "u32",
                            ty::UintTy::U64 | ty::UintTy::Usize => "u64",
                            ty::UintTy::U128 => "u128",
                        }),
                        _ => None,
                    };
                    let literal_suffix = if let Some(suffix) = integral_suffix
                        && !wide_int(match_ty)
                        && let E::Lit(lit) = arm.body.kind
                        && let LitKind::Int(_, LitIntType::Unsuffixed) = lit.node
                    {
                        Some(suffix)
                    } else {
                        None
                    };
                    if shared_guard_binding
                        .is_some_and(|(next_index, _, _)| next_index == index)
                        && let Some((_, left_key, right_key)) = shared_guard_binding.take()
                    {
                        let shared = self
                            .bindings
                            .get(&left_key)
                            .cloned()
                            .unwrap_or_else(|| self.local_name(left_key));
                        self.bindings.insert(right_key, shared);
                    }
                    let fmt_constraint = self.fmt_match_binding_constraint(head, arms, index);
                    if let Some((key, allowed)) = &fmt_constraint {
                        self.fmt_enum_constraints.insert(*key, allowed.clone());
                    }
                    let rebound = error_owner.filter(|_| matches!(arm.pat.kind, PatKind::Wild))
                        .map(|key| {
                            pattern = self.unique_local("baOtherError".into());
                            (key, self.bindings.insert(key, pattern.clone()))
                        });
                    let body = match slice_plan {
                        Some((_, prologue)) => {
                            let mut value = self.direct_value(arm.body)?;
                            if let Some(suffix) = literal_suffix {
                                value = format!("{value}{suffix}");
                            }
                            Self::prepend_prologue(prologue, value)
                        }
                        None => {
                            let mut value = self.direct_value(arm.body)?;
                            if let Some(suffix) = literal_suffix {
                                value = format!("{value}{suffix}");
                            }
                            value
                        }
                    };
                    if let Some((key, previous)) = rebound {
                        if let Some(name) = previous {
                            self.bindings.insert(key, name);
                        } else {
                            self.bindings.remove(&key);
                        }
                    }
                    if let Some((key, _)) = fmt_constraint {
                        self.fmt_enum_constraints.remove(&key);
                    }
                    // A constructor keeps its payload. A generic indexed arm
                    // must own its Copy value before joining an owned arm.
                    let copy_index = matches!(match_ty.kind(), ty::Param(..))
                        && matches!(arm.body.kind, E::Index(..))
                        && self.constructor_argument(e)
                        && self.tcx.type_is_copy_modulo_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                            match_ty,
                        );
                    // A match returning either the trimmed input or a subslice
                    // must own the selected string before leaving the arm.
                    let snapshot_text = crate::types::shared_str(match_ty)
                        && self.program.functions[&self.key].snapshot_text
                        && !self.check.expr_ty(arm.body).is_never()
                        && !self.contains_text_view(e);
                    let body = if copy_index || snapshot_text
                        || (result && self.snapshot_reader_tag(head, arm))
                    {
                        format!("({body}).clone()")
                    } else {
                        body
                    };
                    let body = if at_prologues.is_empty() {
                        body
                    } else {
                        Self::prepend_prologue(at_prologues, body)
                    };
                    let body = if mutable_rebinds.is_empty() {
                        body
                    } else {
                        Self::prepend_prologue(mutable_rebinds, body)
                    };
                    if let Some(patterns) = separate_cases {
                        cases.extend(patterns.iter().map(|part| format!("{part} => {body}")));
                    } else if let Some((condition, optional)) = arm_condition {
                        guarded_arm = Some((condition, body, optional));
                    } else if let Some((condition, yes, optional)) = guarded_arm.take() {
                        cases.push(format!("{condition} {{ {yes} }} else {{ {body} }}"));
                        if optional {
                            cases.push(format!(".None => {body}"));
                        }
                    } else {
                        cases.push(format!("{pattern} => {body}"));
                    }
                }
                if range_without_fallback {
                    // rustc's exhaustiveness proof makes this arm unreachable;
                    // it exists only because Blood does not infer coverage
                    // from arithmetic guards.
                    cases.push("_ => { assert false }".into());
                }
                // A by-value Some binding copies the payload out of the
                // shared node. A Blood view cannot be stored by the arm.
                if let E::Field(base, _) = head.kind
                    && let node = self.check.expr_ty_adjusted(base).peel_refs()
                    && node.ty_adt_def().is_some_and(|def| {
                        self.program.types.binary_trees.contains_key(&def.did())
                    })
                    && arms.iter().all(|arm| arm.guard.is_none()
                        && (self.some_binding(arm.pat).is_some() || self.none_pattern(arm.pat)))
                    && self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        self.check.expr_ty(head),
                    )
                {
                    return Ok(format!("match move ({subject}).clone() {{ {} }}", cases.join(", ")));
                }
                let move_subject = move_payload || error_owner.is_some()
                    || (arms.iter().any(|arm| self.pattern_moves_value(arm.pat))
                        && self.temporary_match_subject(head));
                let move_keyword = if move_subject { "move " } else { "" };
                if split_at && let Some((name, _)) = &hoisted {
                    let (mut outer, mut inner) = (Vec::new(), Vec::new());
                    for (index, arm) in arms.iter().enumerate() {
                        let end = case_starts.get(index + 1).copied().unwrap_or(cases.len());
                        let whole = matches!(arm.pat.kind, PatKind::Binding(..));
                        let group = if whole { &mut inner } else { &mut outer };
                        group.extend(cases[case_starts[index]..end].iter().cloned());
                    }
                    inner.push("_ => { assert false }".into());
                    outer.push(format!("{name} => match {name} {{ {} }}", inner.join(", ")));
                    return Ok(format!("match move {subject} {{ {} }}", outer.join(", ")));
                }
                if let Some((name, _)) = hoisted {
                    let matched = format!("match {move_keyword}{name} {{ {} }}", cases.join(", "));
                    return Ok(block(&[format!("let {name} = {subject}"), matched]));
                }
                Ok(format!(
                    "match {move_keyword}{subject} {{ {} }}",
                    cases.join(", ")
                ))
            }
            _ => Err("unsupported match source".into()),
        }
    }
}

struct StructVariantField {
    key: Option<hir::HirId>,
    name: String,
    source: String,
    copy: String,
}

struct StructVariantWriteback<'tcx> {
    scrut: hir::HirId,
    place: &'tcx Expr<'tcx>,
    variant: String,
    fields: Vec<StructVariantField>,
    replacements: Vec<hir::HirId>,
}

struct Writeback<'tcx> {
    scrut: hir::HirId,
    place: &'tcx Expr<'tcx>,
    key: hir::HirId,
    variant: String,
    assignments: Option<Vec<hir::HirId>>,
}

struct ActiveWriteback {
    key: hir::HirId,
    store: String,
}

// Accept direct field reads and writes, or a dereferenced scalar. Borrowing
// the copy mutably or capturing it could hide a write from the assignment path.
struct PayloadUses<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    array_state: bool,
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    writes: Vec<hir::HirId>,
    violation: bool,
}

impl<'a, 'tcx> PayloadUses<'a, 'tcx> {
    fn new(lower: &'a Lower<'_, 'tcx>, key: hir::HirId) -> Self {
        Self {
            tcx: lower.tcx,
            array_state: lower.program.functions[&lower.key].array_state
                .is_some_and(|(binding, _)| binding == key),
            check: &lower.check,
            key,
            writes: Vec::new(),
            violation: false,
        }
    }

    // The indexed if-let lowering projects the element directly into
    // the vector. Track its mutations as stores of the outer payload too.
    fn element_writes(&mut self, lookup: &'tcx Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(lookup.hir_id);
        let Some((_, hir::Node::Expr(cond))) = parents.next() else {
            return false;
        };
        let Some((_, hir::Node::Expr(branch))) = parents.next() else {
            return false;
        };
        let (E::Let(local), E::If(test, yes, _)) = (&cond.kind, &branch.kind) else {
            return false;
        };
        // Slice lookup returns Option<&mut T>. Some is its only tuple variant.
        let PatKind::TupleStruct(_, [inner], _) = local.pat.kind else {
            return false;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else {
            return false;
        };
        if test.hir_id != cond.hir_id || local.init.hir_id != lookup.hir_id {
            return false;
        }
        let mut element = PayloadUses {
            tcx: self.tcx,
            array_state: false,
            check: self.check,
            key,
            writes: Vec::new(),
            violation: false,
        };
        intravisit::Visitor::visit_expr(&mut element, yes);
        self.writes.extend(element.writes);
        !element.violation
    }

    // Only a direct for-loop source qualifies. The loop lowering checks
    // the iterator methods and audits the element's uses in the body.
    fn array_loop(&mut self, iter: &'tcx Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(iter.hir_id).peekable();
        let mut source = iter;
        if let Some((_, hir::Node::Expr(adapter))) = parents.peek().copied()
            && matches!(adapter.kind, E::MethodCall(_, recv, [_], _) if recv.hir_id == iter.hir_id)
        {
            parents.next();
            source = adapter;
        }
        if let Some((_, hir::Node::Expr(head))) = parents.next()
            && matches!(head.kind, E::Call(_, [arg]) if arg.hir_id == source.hir_id)
            && let Some((_, hir::Node::Expr(branch))) = parents.next()
            && matches!(branch.kind, E::Match(scrutinee, _, MatchSource::ForLoopDesugar) if scrutinee.hir_id == head.hir_id)
        {
            self.writes.push(source.hir_id);
            return true;
        }
        false
    }

    // A plain indexed assignment has one store, after both the value and
    // the index have been evaluated. Reborrows and compound writes can
    // invoke other operations and must be handled separately.
    fn indexed_store(&mut self, access: &'tcx Expr<'tcx>) -> bool {
        let E::Index(_, index, _) = access.kind else {
            return false;
        };
        let element = self.check.expr_ty(access);
        if !self.check.expr_ty(index).is_usize() || !element.is_primitive() || wide_int(element) {
            return false;
        }
        let Some((_, hir::Node::Expr(write))) = self.tcx.hir_parent_iter(access.hir_id).next()
        else {
            return false;
        };
        if !matches!(write.kind, E::Assign(lhs, ..) if lhs.hir_id == access.hir_id) {
            return false;
        }
        self.writes.push(access.hir_id);
        true
    }

    fn projection(&mut self, path: &'tcx Expr<'tcx>) -> bool {
        let mut parents = self.tcx.hir_parent_iter(path.hir_id).peekable();
        let Some((_, hir::Node::Expr(place))) = parents.next() else {
            return false;
        };
        // A window can be the payload itself, rather than a subrecord.
        // Store it back immediately after the update. A read may return
        // the owned window array, but never a loan into the detached copy.
        if self.array_state
            && let E::MethodCall(_, recv, args, _) = place.kind
            && recv.hir_id == path.hir_id
            && let Some(method) = self.check.type_dependent_def_id(place.hir_id)
            && method.is_local() && self.tcx.inherent_impl_of_assoc(method).is_some()
            && let ty::Ref(_, inner, mode) = *self.check.expr_ty_adjusted(path).kind()
            && inner == self.check.expr_ty(path).peel_refs()
        {
            if mode.is_mut() && self.check.expr_ty(place).is_unit() {
                self.writes.push(place.hir_id);
                return true;
            }
            if !mode.is_mut() && args.is_empty()
                && let ty::Adt(option, ty_args) = self.check.expr_ty(
                    self.tcx.hir_body_owned_by(self.check.raw.hir_owner.def_id).value,
                ).kind()
                && self.tcx.is_lang_item(option.did(), crate::LangItem::Option)
                && self.check.expr_ty(place) == ty_args.type_at(0)
            {
                return true;
            }
        }
        // An inherent read through &self can only expose a scalar here.
        if let E::MethodCall(_, recv, ..) = place.kind
            && recv.hir_id == path.hir_id
            && self.check.expr_ty(place).is_primitive()
            && let ty::Ref(_, inner, hir::Mutability::Not) =
                self.check.expr_ty_adjusted(path).kind()
            && *inner == self.check.expr_ty(path).peel_refs()
            && self
                .check
                .type_dependent_def_id(place.hir_id)
                .is_some_and(|method| {
                    method.is_local() && self.tcx.trait_of_assoc(method).is_none()
                })
        {
            return true;
        }
        let vector = self
            .check
            .expr_ty(path)
            .peel_refs()
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()));
        if vector && matches!(place.kind, E::Index(base, ..) if base.hir_id == path.hir_id) {
            return self.indexed_store(place);
        }
        // Inherent Vec operations and scalar slice fill return no loan.
        // The fill lowering rejects non-scalars and evaluates the value
        // before changing any elements.
        if vector
            && let E::MethodCall(_, receiver, ..) = place.kind
            && receiver.hir_id == path.hir_id
            && let Some(method) = self.check.type_dependent_def_id(place.hir_id)
            && self.tcx.trait_of_assoc(method).is_none()
        {
            return match (
                self.tcx.crate_name(method.krate).as_str(),
                self.tcx.item_name(method).as_str(),
            ) {
                ("alloc", "clear" | "push" | "remove") | ("core", "fill") => {
                    self.writes.push(place.hir_id);
                    true
                }
                ("alloc", "len" | "is_empty") => true,
                // These consumers return an index and cannot retain a loan.
                ("core", "iter") => {
                    let Some((_, hir::Node::Expr(search))) = parents.next() else {
                        return false;
                    };
                    matches!(search.kind, E::MethodCall(_, recv, ..) if recv.hir_id == place.hir_id)
                        && self
                            .check
                            .type_dependent_def_id(search.hir_id)
                            .is_some_and(|method| {
                                self.tcx.crate_name(method.krate).as_str() == "core"
                                    && matches!(
                                        self.tcx.item_name(method).as_str(),
                                        "position" | "rposition"
                                    )
                            })
                }
                ("core", "get_mut" | "first_mut" | "last_mut") => self.element_writes(place),
                _ => false,
            };
        }
        // A local unit-returning method updates an owned subrecord. A
        // shared Clone of an indexed element cannot retain the loan.
        if self.array_state && let E::Field(..) = place.kind
            && self.check.expr_ty_adjusted(path).peel_refs() == self.check.expr_ty(path).peel_refs()
            && let Some((_, hir::Node::Expr(call))) = parents.peek().copied()
        {
            if let E::MethodCall(_, recv, _, _) = call.kind
                && recv.hir_id == place.hir_id
                && let Some(method) = self.check.type_dependent_def_id(call.hir_id)
                && method.is_local()
                && self.tcx.trait_of_assoc(method).is_none()
                && self.check.expr_ty(call).is_unit()
                && matches!(self.check.expr_ty_adjusted(place).kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == self.check.expr_ty(place))
            {
                self.writes.push(call.hir_id);
                return true;
            }
            if let E::Index(base, index, _) = call.kind
                && base.hir_id == place.hir_id
                && self.check.expr_ty(place).is_array()
                && self.check.expr_ty(index).is_usize()
                && let hir::Node::Expr(clone) = self.tcx.parent_hir_node(call.hir_id)
                && matches!(clone.kind, E::MethodCall(_, receiver, [], _) if receiver.hir_id == call.hir_id)
                && self.check.type_dependent_def_id(clone.hir_id) == self.tcx.lang_items().clone_fn()
            {
                return true;
            }
        }
        // Vec::push and Vec::clear leave no outstanding loan.
        // Record the call itself as the store, just as for a Vec payload.
        if let E::Field(..) = place.kind
            && self.check.expr_ty_adjusted(path).peel_refs() == self.check.expr_ty(path).peel_refs()
            && self.check.expr_ty(place).ty_adt_def().is_some_and(|def| {
                self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
            })
            && let Some((_, hir::Node::Expr(call))) = parents.peek().copied()
            && let E::MethodCall(_, recv, _, _) = call.kind
            && recv.hir_id == place.hir_id
            && let Some(method) = self.check.type_dependent_def_id(call.hir_id)
            && self.tcx.trait_of_assoc(method).is_none()
            && self.tcx.crate_name(method.krate).as_str() == "alloc"
            && matches!(self.tcx.item_name(method).as_str(), "push" | "clear")
        {
            self.writes.push(call.hir_id);
            return true;
        }
        if let E::Field(..) = place.kind
            && self.check.expr_ty_adjusted(path).peel_refs() == self.check.expr_ty(path).peel_refs()
            && matches!(self.check.expr_ty(place).kind(), ty::Array(element, _) if element.is_primitive() && !wide_int(*element))
            && let Some((_, hir::Node::Expr(iter))) = parents.peek().copied()
            && let E::MethodCall(_, recv, [], _) = iter.kind
            && recv.hir_id == place.hir_id
            && let Some(method) = self.check.type_dependent_def_id(iter.hir_id)
            && self.tcx.item_name(method).as_str() == "iter_mut"
        {
            return self.array_loop(iter);
        }
        if !matches!(place.kind, E::Field(..) | E::Unary(UnOp::Deref, _))
            || self.check.expr_ty_adjusted(path).peel_refs() != self.check.expr_ty(path).peel_refs()
            || matches!(
                self.check.expr_ty_adjusted(place).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return false;
        }
        let ty = self.check.expr_ty(place);
        let scalar_or_text = ty.is_primitive()
            || ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String));
        match parents.next() {
            Some((_, hir::Node::Expr(parent))) => match parent.kind {
                E::Tup(_)
                    if ty.ty_adt_def().is_some_and(|def| {
                        def.is_enum()
                            && def
                                .variants()
                                .iter()
                                .all(|variant| variant.fields.is_empty())
                    }) && self.check.expr_ty_adjusted(place) == ty =>
                {
                    true
                }
                E::Assign(lhs, ..) | E::AssignOp(_, lhs, _) if lhs.hir_id == place.hir_id => {
                    if wide_int(ty) || self.check.type_dependent_def_id(parent.hir_id).is_some() {
                        return false;
                    }
                    self.writes.push(place.hir_id);
                    true
                }
                E::Index(base, ..) if base.hir_id == place.hir_id && ty.is_array() => {
                    self.indexed_store(parent)
                }
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) => true,
                // Nested aggregate projections might hide a write. Only
                // admit a whole-field call through a shared receiver.
                E::MethodCall(_, recv, ..) if recv.hir_id == place.hir_id => {
                    matches!(self.check.expr_ty_adjusted(place).kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == ty || scalar_or_text)
                        || ty.is_primitive()
                }
                E::AddrOf(..) | E::Match(..) | E::Let(..) | E::InlineAsm(..) => false,
                _ => scalar_or_text,
            },
            Some((_, hir::Node::LetStmt(local))) => {
                scalar_or_text
                    && matches!(
                        local.pat.kind,
                        PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::MUT,
                            _,
                            _,
                            None
                        )
                    )
            }
            _ => scalar_or_text,
        }
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for PayloadUses<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Closure(closure)
                if self
                    .tcx
                    .upvars_mentioned(closure.def_id)
                    .is_some_and(|captures| captures.contains_key(&self.key)) =>
            {
                self.violation = true
            }
            E::Path(ref path) if self.check.qpath_res(path, e.hir_id) == Res::Local(self.key) => {
                if !self.projection(e) {
                    self.violation = true;
                }
            }
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}

struct WritebackScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    scrut: hir::HirId,
    replacing_indices: bool,
    allowed: HashSet<hir::HirId>,
    violation: bool,
}

struct OptionAsMutScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    root: hir::HirId,
    allowed: HashSet<hir::HirId>,
    methods: Vec<DefId>,
    defer_writeback: bool,
    replacements: Vec<hir::HirId>,
    owner_calls: Vec<(hir::HirId, DefId)>,
    violation: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for OptionAsMutScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::MethodCall(_, receiver, [], _) if self.defer_writeback
                && let E::Path(ref path) = receiver.kind
                && self.check.qpath_res(path, receiver.hir_id) == Res::Local(self.root)
                && let Some(id) = self.check.type_dependent_def_id(e.hir_id) =>
            {
                self.owner_calls.push((e.hir_id, id));
                return;
            }
            E::Assign(place, value, _) if self.defer_writeback
                && let E::Unary(UnOp::Deref, owner) = place.kind
                && let E::Path(ref path) = owner.kind
                && self.check.qpath_res(path, owner.hir_id) == Res::Local(self.root) =>
            {
                self.replacements.push(place.hir_id);
                self.visit_expr(value);
                return;
            }
            E::Break(..) | E::Continue(..) => self.violation |= !self.defer_writeback,
            E::Match(_, _, MatchSource::TryDesugar(_)) => self.violation |= !self.defer_writeback,
            E::AddrOf(_, _, target) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                intravisit::walk_expr(&mut nested, target);
                if nested.found {
                    let mut cursor = target;
                    let mut projection = false;
                    loop {
                        match cursor.kind {
                            E::Field(base, _) => cursor = base,
                            E::DropTemps(inner)
                            | E::Use(inner, _)
                            | E::Unary(UnOp::Deref, inner) => cursor = inner,
                            E::Path(ref path) => {
                                projection = matches!(
                                    self.check.qpath_res(path, cursor.hir_id),
                                    Res::Local(id) if id == self.key
                                );
                                break;
                            }
                            _ => break,
                        }
                    }
                    if !(self.defer_writeback && projection) {
                        self.violation = true;
                    }
                }
            }
            E::Unary(UnOp::Deref, inner) => {
                if let E::Path(ref path) = inner.kind
                    && matches!(
                        self.check.qpath_res(path, inner.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.allowed.insert(inner.hir_id);
                }
            }
            E::Field(base, _) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                <KeyUseScan as intravisit::Visitor>::visit_expr(&mut nested, base);
                if nested.found
                    && self.defer_writeback
                    && let E::Path(ref path) = base.kind
                    && matches!(
                        self.check.qpath_res(path, base.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.allowed.insert(base.hir_id);
                }
            }
            E::MethodCall(_, receiver, ..) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                <KeyUseScan as intravisit::Visitor>::visit_expr(&mut nested, receiver);
                if nested.found {
                    if let E::Path(ref path) = receiver.kind
                        && matches!(
                            self.check.qpath_res(path, receiver.hir_id),
                            Res::Local(id) if id == self.key
                        )
                    {
                        self.allowed.insert(receiver.hir_id);
                    }
                    if let Some(id) = self.check.type_dependent_def_id(e.hir_id) {
                        self.methods.push(id);
                    } else {
                        self.violation = true;
                    }
                }
            }
            // Closure captures can be lowered through capture places rather
            // than direct references to the alias, so any closure is kept
            // conservative here.
            E::Closure(_) => self.violation = true,
            E::Path(ref path) => match self.check.qpath_res(path, e.hir_id) {
                Res::Local(id) if id == self.key && !self.allowed.contains(&e.hir_id) => {
                    self.violation = true;
                }
                Res::Local(id) if id == self.root => self.violation = true,
                _ => (),
            },
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}

struct OptionRefMutAliasScan {
    key: hir::HirId,
    violation: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for OptionRefMutAliasScan {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let is_key = |expr: &'tcx Expr<'tcx>| {
            let E::Path(hir::QPath::Resolved(_, path)) = expr.kind else {
                return false;
            };
            matches!(path.res, Res::Local(id) if id == self.key)
        };
        if let E::MethodCall(_, receiver, args, _) = e.kind {
            let mut receiver = receiver;
            while let E::DropTemps(inner)
            | E::Use(inner, _)
            | E::Unary(UnOp::Deref, inner)
            | E::AddrOf(_, _, inner) = receiver.kind
            {
                receiver = inner;
            }
            if is_key(receiver) {
                for arg in args {
                    self.visit_expr(arg);
                }
                return;
            }
        }
        if let E::Assign(place, value, _) = e.kind {
            let mut target = place;
            while let E::DropTemps(inner) | E::Use(inner, _) | E::Unary(UnOp::Deref, inner) =
                target.kind
            {
                target = inner;
            }
            if is_key(target) {
                self.visit_expr(value);
                return;
            }
        }
        if is_key(e) {
            self.violation = true;
        }
        intravisit::walk_expr(self, e);
    }
}

struct LoanBindingScan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    key: hir::HirId,
    wrapper: bool,
    violation: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for LoanBindingScan<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if self.wrapper && let E::Closure(closure) = e.kind
            && self.lower.tcx.upvars_mentioned(closure.def_id)
                .is_some_and(|captures| captures.contains_key(&self.key))
        {
            self.violation = true;
        }
        // Replacing the pointee does not transfer the binding. Still check
        // the right-hand side for a move or a reborrow of the same loan.
        if !self.wrapper && let E::Assign(place, value, _) = e.kind
            && let E::Unary(hir::UnOp::Deref, binding) = place.kind
            && let E::Path(ref path) = binding.kind
            && self.lower.check.qpath_res(path, binding.hir_id) == Res::Local(self.key)
        {
            self.visit_expr(value);
            return;
        }
        if let E::MethodCall(_, receiver, args, _) = e.kind
            && let E::Path(ref path) = receiver.kind
            && (!self.wrapper || crate::program::builtin_reborrow(
                self.lower.check.expr_adjustments(receiver),
            ))
            && matches!(
                self.lower.check.qpath_res(path, receiver.hir_id),
                Res::Local(id) if id == self.key
            )
        {
            for arg in args {
                self.visit_expr(arg);
            }
            return;
        }
        if let E::Path(ref path) = e.kind
            && matches!(
                self.lower.check.qpath_res(path, e.hir_id),
                Res::Local(id) if id == self.key
            )
        {
            // Only a direct owner of another matched loan is reborrowed
            // here. Its inner defer writes back before this arm exits.
            if !self.wrapper && let hir::Node::Expr(call) = self.lower.tcx.parent_hir_node(e.hir_id)
                && let hir::Node::Expr(parent) = self.lower.tcx.parent_hir_node(call.hir_id)
                && let E::Match(head, ..) = parent.kind
                && head.hir_id == call.hir_id
                && let Some((loan, owner)) = self.lower.loan_source(call)
                && owner.hir_id == e.hir_id
                && matches!(loan.kind, crate::program::LoanProjectionKind::EnumVariantKeyed(..)
                    | crate::program::LoanProjectionKind::EnumVariantKeyedInsert(..)
                    | crate::program::LoanProjectionKind::EnumVariantIndexed(..))
            {
                return;
            }
            self.violation = true;
        }
        intravisit::walk_expr(self, e);
    }
}

struct KeyUseScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    found: bool,
}

struct WriteScan<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    root: hir::HirId,
    found: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for WriteScan<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        let target = match e.kind {
            E::Assign(place, ..)
            | E::AssignOp(_, place, _)
            | E::AddrOf(_, hir::Mutability::Mut, place) => Some(place),
            E::MethodCall(_, receiver, ..)
                if matches!(
                    self.lower.check.expr_ty_adjusted(receiver).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) =>
            {
                Some(receiver)
            }
            _ => None,
        };
        self.found |= target.is_some_and(|place| self.lower.place_root(place) == Some(self.root));
        intravisit::walk_expr(self, e);
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for KeyUseScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        // The default HIR walk skips nested bodies. A captured binding is
        // still used even when it has no path in the enclosing expression.
        self.found |= match e.kind {
            E::Closure(closure) => self
                .check
                .tcx
                .upvars_mentioned(closure.def_id)
                .is_some_and(|captures| captures.contains_key(&self.key)),
            E::Path(ref path) => self.check.qpath_res(path, e.hir_id) == Res::Local(self.key),
            _ => false,
        };
        if !self.found {
            intravisit::walk_expr(self, e);
        }
    }
}

// Guards that call user code or an overloaded operator cannot live in a
// pure Blood pattern guard. Type parameters are conservative: the witness
// selected for them is not a primitive built-in.
struct GuardBodyScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    effect: bool,
}

impl<'a, 'tcx> GuardBodyScan<'a, 'tcx> {
    fn new(check: &'a Checked<'tcx>) -> Self {
        Self { check, effect: false }
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for GuardBodyScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Call(..) | E::MethodCall(..) | E::Assign(..) | E::AssignOp(..) => {
                self.effect = true;
            }
            E::Binary(_, left, right) => {
                let generic_operand = [left, right].iter().any(|operand| {
                    matches!(
                        self.check.expr_ty(operand).peel_refs().kind(),
                        ty::Param(_) | ty::Alias(..)
                    )
                });
                self.effect |= generic_operand || self.check.type_dependent_def_id(e.hir_id).is_some();
            }
            E::Unary(_, inner) | E::Index(inner, _, _) => {
                self.effect |= matches!(
                    self.check.expr_ty(inner).peel_refs().kind(),
                    ty::Param(_) | ty::Alias(..)
                ) || self.check.type_dependent_def_id(e.hir_id).is_some();
            }
            _ => {}
        }
        intravisit::walk_expr(self, e);
    }
}

struct EffectScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    locals: HashSet<hir::HirId>,
    computed: bool,
    effects: bool,
    closure: bool,
}

impl<'a, 'tcx> EffectScan<'a, 'tcx> {
    fn new(check: &'a Checked<'tcx>) -> Self {
        Self {
            check,
            locals: HashSet::new(),
            computed: false,
            effects: false,
            closure: false,
        }
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for EffectScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Path(ref path) => {
                if let Res::Local(id) = self.check.qpath_res(path, e.hir_id) {
                    self.locals.insert(id);
                    self.closure |= self.check.expr_ty(e).peel_refs().is_closure();
                }
            }
            E::Index(..) => self.computed = true,
            E::Call(..) | E::MethodCall(..) => {
                self.computed = true;
                self.effects = true;
            }
            E::Assign(..) | E::AssignOp(..) => self.effects = true,
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}

struct PanicAssertScan<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a Checked<'tcx>,
    found: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for PanicAssertScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Call(fun, _) = e.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && matches!(
                self.tcx.def_path_str(id).as_str(),
                "core::panicking::panic_assert_failed" | "core::panicking::assert_failed"
            )
        {
            self.found = true;
        }
        intravisit::walk_expr(self, e);
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for WritebackScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            // Replace already checked every use of the owner. Its fields
            // must still stay local, including on branches that keep the
            // current variant. Allow only scalar arithmetic, a shared index
            // range and calls on mutable index buffers returning a bool.
            E::Closure(closure) if self.replacing_indices => {
                self.violation |= self.check.tcx.upvars_mentioned(closure.def_id)
                    .is_some_and(|vars| vars.contains_key(&self.key));
            }
            E::Binary(_, left, right) if self.replacing_indices
                && self.check.expr_ty(e).is_usize()
                && self.check.expr_ty(left).peel_refs().is_usize()
                && self.check.expr_ty(right).peel_refs().is_usize() =>
            {
                self.allowed.extend([left.hir_id, right.hir_id]);
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, target)
                if self.replacing_indices
                    && let E::Index(base, _, _) = target.kind
                    && matches!(self.check.expr_ty(target).kind(), ty::Slice(t) if t.is_usize()) =>
            {
                self.allowed.insert(base.hir_id);
            }
            E::Call(callee, args) if self.replacing_indices
                && matches!(self.check.expr_ty(callee).kind(), ty::FnDef(id, _) if id.is_local())
                && self.check.expr_ty(e).is_bool()
                && args.iter().all(|arg| matches!(self.check.expr_ty_adjusted(arg).kind(),
                    ty::Ref(_, t, hir::Mutability::Mut)
                        if matches!(t.kind(), ty::Slice(item) if item.is_usize()))) =>
            {
                self.allowed.extend(args.iter().map(|arg| arg.hir_id));
            }
            // A direct store into the copied payload is committed by defer.
            // Keep scanning the RHS for escaping aliases and owner overlap.
            E::Assign(lhs, _, _)
                if let E::Field(base, _) = lhs.kind
                    && let E::Path(ref path) = base.kind
                    && self.check.expr_ty_adjusted(base).peel_refs()
                        == self.check.expr_ty(base).peel_refs()
                    && self.check.qpath_res(path, base.hir_id) == Res::Local(self.key) =>
            {
                self.allowed.insert(base.hir_id);
            }
            E::AddrOf(_, _, target) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                intravisit::walk_expr(&mut nested, target);
                if nested.found {
                    self.violation = true;
                }
            }
            E::MethodCall(_, receiver, args, _) => {
                if let E::Path(ref path) = receiver.kind
                    && matches!(
                        self.check.qpath_res(path, receiver.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.allowed.insert(receiver.hir_id);
                    for arg in args {
                        self.visit_expr(arg);
                    }
                    return;
                }
            }
            E::Unary(UnOp::Deref, inner) => {
                if let E::Path(ref path) = inner.kind
                    && matches!(
                        self.check.qpath_res(path, inner.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.allowed.insert(inner.hir_id);
                }
            }
            E::Path(ref path) => match self.check.qpath_res(path, e.hir_id) {
                Res::Local(id) if id == self.key && !self.allowed.contains(&e.hir_id) => {
                    self.violation = true;
                }
                Res::Local(id) if id == self.scrut && !self.replacing_indices => self.violation = true,
                _ => (),
            },
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}
