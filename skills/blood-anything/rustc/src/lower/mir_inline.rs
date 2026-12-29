mod array_map;
mod chunks;
mod cells;
mod formatting;
mod panic_format;

use super::*;
use crate::LangItem;
use crate::types::{projection_name, trait_name, type_param_name};
use rustc_abi::{Size, TagEncoding};
use rustc_middle::mir;
use rustc_middle::mir::interpret::{GlobalAlloc, alloc_range};
use rustc_middle::ty::TypeFoldable;

// MIR proof that a by-value type-parameter input is consumed with exact
// affine semantics inside this body. Drop elaboration has already run on
// optimized MIR, so an input whose local never appears as the base of a
// Drop or DropAndReplace terminator needs no drop glue on any path,
// including early returns: had it needed one, the elaborator would have
// inserted the terminator. Move linearity itself is already enforced by
// rustc on the callee body, and reborrows cannot outlive a move in valid
// MIR, so drop absence is the remaining semantic obligation.
// The input value does not stay in its entry local: MIR may move it into
// other locals, aggregate fields, or nested calls. The proof therefore
// collects the transitive move chain — straight moves, aggregate operands
// and call arguments — and accepts a drop of any chain local only when the
// dropped type has no observable glue. Drops of values outside the chain
// are the callee's own temporaries and not the input's concern.
fn mir_input_drop_free<'tcx>(
    body: &mir::Body<'tcx>,
    local: mir::Local,
    tcx: rustc_middle::ty::TyCtxt<'tcx>,
    mut drop_inert: impl FnMut(rustc_middle::ty::Ty<'tcx>) -> bool,
    mut instantiate: impl FnMut(rustc_middle::ty::Ty<'tcx>) -> rustc_middle::ty::Ty<'tcx>,
) -> bool {
    let mut chain: Vec<mir::Local> = vec![local];
    let mut cursor = 0;
    while cursor < chain.len() {
        let source = chain[cursor];
        cursor += 1;
        for block in body.basic_blocks.iter() {
            for statement in &block.statements {
                let mir::StatementKind::Assign(assign) = &statement.kind else {
                    continue;
                };
                let (dest, rvalue) = &**assign;
                // Follow local roots conservatively through projections:
                // moving a chain value into a field transfers it to the
                // destination's root local, and moving out of a projection
                // of a chain local carries the value into the destination.
                let moves_source = match rvalue {
                    mir::Rvalue::Use(mir::Operand::Move(place), _) => place.local == source,
                    mir::Rvalue::Aggregate(_, operands) => operands.iter().any(|operand| {
                        matches!(operand, mir::Operand::Move(place) if place.local == source)
                    }),
                    _ => false,
                };
                if moves_source && !chain.contains(&dest.local) {
                    chain.push(dest.local);
                }
            }
            // A move into a call argument transfers the value to the callee;
            // inlining evaluates the callee body, whose own chain is checked
            // when its inputs are admitted, so the transfer is sound there.
        }
    }
    !body.basic_blocks.iter().any(|block| {
        if let mir::TerminatorKind::Drop { ref place, .. } = block.terminator().kind
            && chain.contains(&place.local)
        {
            let ty = place.ty(&body.local_decls, tcx).ty;
            // Drop terminators in the generic MIR cover types that only
            // possibly need glue: instantiated at the concrete arguments a
            // drop-inert type makes the terminator a genuine no-op, so the
            // proof must evaluate the instantiated type — the generic one
            // is conservative to the point of refusing non-capturing
            // closures moved through borrowed captures.
            return !drop_inert(instantiate(ty));
        }
        false
    })
}

pub(super) struct SliceReborrow<'a, 'tcx> {
    pub wrapper: Ty<'tcx>,
    pub element: Ty<'tcx>,
    pub project: DefId,
    pub args: ty::GenericArgsRef<'tcx>,
    pub bounds: &'a str,
    pub statements: &'a mut Vec<String>,
    pub at_access: Option<&'a mut Vec<String>>,
}

#[derive(Clone)]
struct MirValue<'tcx> {
    text: String,
    ty: Ty<'tcx>,
    shape: MirShape<'tcx>,
}

#[derive(Clone)]
enum MirShape<'tcx> {
    Plain,
    // Facts produced by a length test on an immutable slice. The
    // address never becomes an observable Blood value.
    FixedSlice(u64),
    SliceAddress {
        element: Ty<'tcx>,
        width: u64,
        align: u64,
    },
    // Provenance of a mutable slice or one of its contiguous ranges. The
    // text is the backing storage place; start/end are Blood u64 indices in
    // that storage. This is never a value: writes are decomposed through the
    // transparent layout checked at the mutable dereference.
    MutSliceAddress {
        element: Ty<'tcx>,
        align: Option<u64>,
        projection: Option<String>,
        start: String,
        end: String,
        setup: Option<String>,
    },
    // The unrepresented fields of this particular owner are all None.
    EmptyPartial,
    BoxStorage(Ty<'tcx>),
    BoxDeref,
    BoxAddress {
        target: Ty<'tcx>,
        box_text: String,
        align: u64,
        dereferenceable: bool,
    },
    ScalarConst(u128),
    // Provenance of a slice length through the references and tuples that
    // rustc expands for `assert_eq!`. The local is the shared slice parameter
    // or temporary whose metadata produced this scalar.
    SliceLen { source: mir::Local, frame: usize },
    // Evidence captured when a boolean equality was evaluated: one operand
    // was the length of a stable shared slice and the other this width. The
    // boolean text remains the runtime comparison; this is only branchproof metadata.
    SliceLenEq { source: mir::Local, width: u64, frame: usize },
    // Symbolic compiler layout constants used only inside raw-pointer
    // validity proofs. They are not numeric Blood values; any observable use
    // is rejected as an address-like unrepresentable shape.
    AlignConst(Ty<'tcx>),
    AlignMask(Ty<'tcx>),
    // Inclusive unsigned integer bounds proven from bitwise operations.
    // This is only machine-local reasoning metadata; rendering still uses text.
    ScalarRange { min: u128, max: u128 },
    Tuple(Vec<MirValue<'tcx>>),
    // A runtime enum value after a MIR downcast. The variant is statically
    // known at that projection even though the payload is not a structural
    // compile-time value.
    EnumVariant(rustc_abi::VariantIdx),
    // The residual of Option's Try impl carries no information. Internally the
    // branch result can therefore reuse the original Option representation:
    // Some is Continue and None is Break. This never crosses the inline boundary.
    ControlFlowOption,
    ControlFlowOptionVariant(rustc_abi::VariantIdx),
    // The text is a stable assignable place behind a mutable reference, not
    // a copy of the referenced value.
    MutablePlace,
    // A scalar owned by one closure environment, stored outside the machine
    // loop so repeated calls read the value written by the preceding call.
    ScalarCapture,
    Closure(
        rustc_span::def_id::DefId,
        ty::GenericArgsRef<'tcx>,
        Vec<MirValue<'tcx>>,
    ),
    // A type parameter the caller declared as a Blood callable. The text is
    // the callable variable; like a closure it is second-class and must be
    // invoked, never materialised into a value position. The booleans mark
    // which inputs the invocation consumes.
    CallableParam(Vec<bool>),
    Adt {
        variant: rustc_abi::VariantIdx,
        fields: Vec<MirValue<'tcx>>,
    },
    // Runtime discriminant of one enum value. The base text is the erased
    // representation of that exact value in this machine, and `allowed` is a
    // control-flow fact proven by enclosing switch branches.
    EnumTag {
        base_text: String,
        base_ty: Ty<'tcx>,
        allowed: Option<Vec<u128>>,
    },
    // Only the formal shared object, never an arbitrary dynamic value.
    FormatCallback,
    FormatArgument(Box<MirValue<'tcx>>),
    FormatArgumentDebug(Box<MirValue<'tcx>>),
    Diverging,
    FormatTemplate(Vec<u8>),
    FormattedText,
    FormatArgumentsText,
    LocalTail(Key<'tcx>),
    // A concrete value behind a trait object coercion. The erased text and
    // type describe the concrete implementor, while `object` retains the
    // dispatch contract selected by the final unsize adjustment.
    DynConcrete {
        object: Ty<'tcx>,
        implementor: Ty<'tcx>,
    },
}

struct MirInline<'a, 'b, 'tcx> {
    lower: &'a mut Lower<'b, 'tcx>,
    body: &'tcx mir::Body<'tcx>,
    args: ty::GenericArgsRef<'tcx>,
    depth: usize,
    // Unique producer frame for machine-local proof metadata. Depth alone is
    // not enough: two calls to the same body at the same depth are distinct
    // frames, as is every recursive activation.
    frame: usize,
    // Machine mode only: mutable borrows recorded as aliases of their place,
    // so a mutation method through the borrow writes the original variable.
    aliases: std::cell::RefCell<HashMap<mir::Local, String>>,
    alias_shapes: std::cell::RefCell<HashMap<mir::Local, MirShape<'tcx>>>,
    // Machine mode only: closure locals hold their captures and definition,
    // because Blood cannot name a closure type. Calls through them evaluate
    // the closure MIR inline.
    closures: std::cell::RefCell<
        HashMap<
            mir::Local,
            (
                rustc_span::def_id::DefId,
                ty::GenericArgsRef<'tcx>,
                Vec<MirValue<'tcx>>,
            ),
        >,
    >,
    // Machine mode only: a borrow of a closure is the receiver of a standard
    // closure trait call. It has no Blood place, so track the borrowed closure local.
    closure_refs: std::cell::RefCell<HashMap<mir::Local, mir::Local>>,
    // Machine locals aliasing a caller slot without any binding (hoisted
    // affine inputs): they are never re-initialised inside this frame, so
    // moving them inside the dispatch loop is textually a re-move to
    // Blood even when MIR proves single execution. Moves are only sound
    // in the separated entry prelude of a top-level machine, where
    // re-execution re-evaluates the whole machine block.
    affine_aliases: std::cell::RefCell<std::collections::HashSet<mir::Local>>,
    machine_in_entry_prelude: std::cell::Cell<bool>,
    machine_loop_writes: std::cell::RefCell<std::collections::HashSet<mir::Local>>,
    machine_write_blocks: std::cell::RefCell<std::collections::HashMap<mir::Local, Vec<mir::BasicBlock>>>,
    machine_current_bb: std::cell::Cell<mir::BasicBlock>,
    machine_cyclic_blocks: std::cell::RefCell<std::collections::HashSet<mir::BasicBlock>>,
    // True when this machine's block is emitted outside every enclosing
    // dispatch loop — a top-level machine always is, a nested one only
    // when the enclosing frame produces it inside its own separated entry
    // prelude, transitively. Input moves are sound there because the whole
    // block re-evaluates per enclosing execution.
    machine_emitted_sound: bool,
    machine_current_cyclic: std::cell::Cell<bool>,
    machine: bool,
    // Machine locals of parametric type have no zero value in Blood.
    // They are declared as Option slots initialized to None; writes wrap
    // and reads unwrap. Valid MIR never reads before initialization.
    option_wrapped: std::cell::RefCell<std::collections::HashSet<mir::Local>>,
    has_bounds_check: bool,
    // Follow only a statically determined path to an infallible tail write.
    fmt_tail: bool,
    // Machine-scope slots holding escaped mutable-view index pairs. They are
    // assigned when the callee machine runs and read after the control-flow
    // machine finishes, outside the arm that produced the reference.
    mutable_view_declarations: Vec<String>,
    // Control-flow restrictions proven by enclosing discriminant switches.
    // They apply only to the enum value with exactly this representation text.
    enum_constraints: Vec<(String, Ty<'tcx>, Vec<u128>)>,
}

fn mir_tuple_text(parts: &[String]) -> String {
    if parts.len() == 1 {
        format!("(BaTuple1 {{ field0: {} }})", parts[0])
    } else {
        format!("({})", parts.join(", "))
    }
}

// The exact construction recipe of a pure constructor callee: which call
// input (1-based MIR parameter) or zero-sized constant feeds each aggregate
// field, in field order, with the real variant. Anything that cannot be
// mapped exactly — reordering is fine, substitution or duplication is not —
// rejects the constructor rather than guessing.
#[derive(Clone)]
enum ConstructorField<'tcx> {
    Input(usize),
    Const(mir::Operand<'tcx>),
}

struct ConstructorShape<'tcx> {
    variant: rustc_abi::VariantIdx,
    fields: Vec<ConstructorField<'tcx>>,
    written_at: usize,
    arg_count: usize,
}

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    fn structured(
        lower: &'a mut Lower<'b, 'tcx>,
        body: &'tcx mir::Body<'tcx>,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Self {
        Self {
            lower,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: Default::default(),
            alias_shapes: Default::default(),
            closures: Default::default(),
            closure_refs: Default::default(),
            affine_aliases: Default::default(),
            machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        }
    }

    fn tcx(&self) -> TyCtxt<'tcx> {
        self.lower.tcx
    }

    fn normalize_ty(&self, ty: Ty<'tcx>) -> Ty<'tcx> {
        if !ty.has_aliases() {
            return ty;
        }
        let env = if ty.has_non_region_param() {
            ty::TypingEnv::post_analysis(self.tcx(), self.lower.id)
        } else {
            ty::TypingEnv::fully_monomorphized()
        };
        // Even a closed type can project through an opaque impl Iterator.
        // Keep unresolved aliases for the caller's rejection checks.
        let normalized = self
            .tcx()
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .unwrap_or(ty);
        crate::types::reveal_local_iterators_deep(self.tcx(), normalized, 0)
    }

    fn instantiate_ty(&self, value: Ty<'tcx>) -> Ty<'tcx> {
        let ty = ty::EarlyBinder::bind(self.tcx(), value)
            .instantiate(self.tcx(), self.args)
            .skip_normalization();
        self.normalize_ty(ty)
    }

    fn instantiate<T: TypeFoldable<TyCtxt<'tcx>> + Copy>(&self, value: T) -> T {
        ty::EarlyBinder::bind(self.tcx(), value)
            .instantiate(self.tcx(), self.args)
            .skip_normalization()
    }

    fn local_ty(&self, local: mir::Local) -> Ty<'tcx> {
        self.instantiate_ty(self.body.local_decls[local].ty)
    }

    fn place_ty(&self, place: mir::Place<'tcx>) -> Ty<'tcx> {
        self.instantiate_ty(place.ty(&self.body.local_decls, self.tcx()).ty)
    }

    fn place_ty_of(&self, operand: &mir::Operand<'tcx>) -> Ty<'tcx> {
        self.instantiate_ty(operand.ty(&self.body.local_decls, self.tcx()))
    }

    // A shared slice copied into a temporary solely for the next statement's
    // PtrMetadata can be read in place. Count all MIR uses, including borrows
    // and projections, so no other read or mutation loses its stored value.
    fn slice_metadata_sources(&self) -> HashMap<mir::Local, mir::Place<'tcx>> {
        use mir::visit::{PlaceContext, Visitor};
        struct Uses(Vec<usize>);
        impl<'tcx> Visitor<'tcx> for Uses {
            fn visit_local(&mut self, local: mir::Local, context: PlaceContext, _: mir::Location) {
                if context.is_use() {
                    self.0[local.as_usize()] += 1;
                }
            }
        }
        let mut sources = HashMap::new();
        for data in self.body.basic_blocks.iter() {
            for pair in data.statements.windows(2) {
                if let mir::StatementKind::Assign(first) = &pair[0].kind
                    && let Some(tmp) = first.0.as_local()
                    && tmp.as_usize() > self.body.arg_count
                    && let mir::Rvalue::Use(mir::Operand::Copy(source), _) = first.1
                    && let mir::StatementKind::Assign(second) = &pair[1].kind
                    && let mir::Rvalue::UnaryOp(mir::UnOp::PtrMetadata, op) = &second.1
                    && op.place().and_then(|p| p.as_local()) == Some(tmp)
                    && crate::types::shared_slice(self.local_ty(tmp))
                {
                    sources.insert(tmp, source);
                }
            }
        }
        if !sources.is_empty() {
            let mut uses = Uses(vec![0; self.body.local_decls.len()]);
            uses.visit_body(self.body);
            sources.retain(|local, _| uses.0[local.as_usize()] == 2);
        }
        sources
    }

    // How many statements or calls write the whole local, parameters included.
    fn assignments(&self, local: mir::Local) -> usize {
        let whole = |place: &mir::Place<'tcx>| place.as_local() == Some(local);
        let parameter =
            usize::from(local.as_usize() != 0 && local.as_usize() <= self.body.arg_count);
        parameter
            + self
                .body
                .basic_blocks
                .iter()
                .map(|data| {
                    data.statements
                        .iter()
                        .filter(|statement| {
                            matches!(&statement.kind, mir::StatementKind::Assign(assign) if whole(&assign.0))
                        })
                        .count()
                        + usize::from(matches!(
                            &data.terminator().kind,
                            mir::TerminatorKind::Call { destination, .. } if whole(destination)
                        ))
                })
                .sum::<usize>()
    }


    // Invariance for nested-frame input aliasing: the slot must hold the
    // same value at every point of the machine, because the aliased nested
    // frame reads and writes it at the textual position of the move while
    // the machine may revisit surrounding blocks. A single MIR write
    // statement inside a loop executes many times, so instruction count is
    // not execution count: only a parameter never written (its value is
    // fixed by the caller) or a local written exactly once in the entry
    // block (which runs exactly once per call, before any cycle) qualify.
    // Writes through projections mutate part of the value without counting
    // as whole-place assignments, so any projected write to the local
    // disqualifies it. Writes through mutable borrows before the move are
    // observed exactly by the aliased slot, and after the move borrow
    // checking has already killed every borrow of the source.
    fn emitted_sound_transitive(&self) -> bool {
        self.machine_emitted_sound && self.machine_in_entry_prelude.get()
    }

    fn machine_local_invariant(&self, local: mir::Local) -> bool {
        if self.assignments(local) != 1 {
            return false;
        }
        let projected_write = self
            .body
            .basic_blocks
            .iter()
            .any(|data| {
                data.statements.iter().any(|statement| {
                    matches!(&statement.kind, mir::StatementKind::Assign(assign)
                        if assign.0.local == local && !assign.0.projection.is_empty())
                }) || matches!(
                    &data.terminator().kind,
                    mir::TerminatorKind::Call { destination, .. }
                        if destination.local == local && !destination.projection.is_empty()
                )
            });
        if projected_write {
            return false;
        }
        if local.as_usize() >= 1 && local.as_usize() <= self.body.arg_count {
            return true;
        }
        self.body.basic_blocks[mir::START_BLOCK]
            .statements
            .iter()
            .any(|statement| {
                matches!(&statement.kind, mir::StatementKind::Assign(assign)
                    if assign.0.as_local() == Some(local))
            })
            || matches!(
                &self.body.basic_blocks[mir::START_BLOCK].terminator().kind,
                mir::TerminatorKind::Call { destination, .. } if destination.as_local() == Some(local)
            )
    }

    // Semantic constructor detection: the callee body reduces to one ADT
    // aggregate of its inputs written to the return place, with no other
    // observable effect. Optimized MIR threads the inputs through straight
    // moves and appends drop terminators for the generic parameters, but
    // every input is consumed into the aggregate, so those drops are dead
    // on every execution path — the conditional drop flag is always false.
    // Such a callee needs no machine of its own: the parent evaluates it
    // as the aggregate construction directly, keeping closure fields
    // virtual instead of forcing them across the machine boundary.
    fn constructor_shape(
        tcx: rustc_middle::ty::TyCtxt<'tcx>,
        id: rustc_span::def_id::DefId,
    ) -> Option<ConstructorShape<'tcx>> {
        Self::constructor_shape_fueled(tcx, id, 4)
    }

    // A pure constructor either aggregates its inputs directly or delegates
    // whole to exactly one inner constructor, threading a subset of its
    // inputs unchanged. The delegation composes: the inner field recipe is
    // re-expressed in terms of the outer call inputs, so the parent machine
    // evaluates the whole chain as one construction. Fuel bounds the chain.
    fn constructor_shape_fueled(
        tcx: rustc_middle::ty::TyCtxt<'tcx>,
        id: rustc_span::def_id::DefId,
        fuel: usize,
    ) -> Option<ConstructorShape<'tcx>> {
        if fuel == 0 || !tcx.is_mir_available(id) {
            return None;
        }
        let body = tcx.optimized_mir(id);
        // trace: local -> the input parameter it ultimately moves from
        let mut input_of: HashMap<mir::Local, mir::Local> = HashMap::new();
        for local in 1..=body.arg_count {
            input_of.insert(mir::Local::from_usize(local), mir::Local::from_usize(local));
        }
        // The control flow must be a single linear chain from the entry block
        // to the return: any conditional edge could skip or repeat effects,
        // so only Goto/Drop/one constructor Call terminators may forward the
        // walk. Blocks off the chain are unreachable and never execute.
        let mut order: Vec<mir::BasicBlock> = Vec::new();
        let mut cursor = mir::START_BLOCK;
        let mut returned = false;
        let mut calls = 0usize;
        for _ in 0..body.basic_blocks.len() + 1 {
            order.push(cursor);
            match &body.basic_blocks[cursor].terminator().kind {
                mir::TerminatorKind::Goto { target } => cursor = *target,
                mir::TerminatorKind::Drop { target, .. } => cursor = *target,
                mir::TerminatorKind::Call { target: Some(target), .. } => {
                    calls += 1;
                    cursor = *target;
                }
                mir::TerminatorKind::Return => {
                    returned = true;
                    break;
                }
                _ => return None,
            }
        }
        if !returned || calls > 1 {
            return None;
        }
        let mut shape: Option<ConstructorShape> = None;
        let mut consumed: Vec<mir::Local> = Vec::new();
        // delegation: callee id, operands, destination local, chain position
        let mut delegation: Option<(rustc_span::def_id::DefId, Vec<mir::Operand<'tcx>>, mir::Local, usize)> = None;
        // locals chaining the delegation result into the return place
        let mut result_chain: Vec<mir::Local> = Vec::new();
        for (position, block) in order.iter().enumerate() {
            let data = &body.basic_blocks[*block];
            for statement in &data.statements {
                match &statement.kind {
                    mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_)
                    | mir::StatementKind::Nop | mir::StatementKind::FakeRead(_) => {}
                    mir::StatementKind::Assign(assign) => {
                        let (dest, rvalue) = &**assign;
                        match rvalue {
                            mir::Rvalue::Use(mir::Operand::Move(place), _)
                                if place.projection.is_empty()
                                    && dest.projection.is_empty() =>
                            {
                                if input_of.contains_key(&place.local) {
                                    let source = input_of[&place.local];
                                    input_of.insert(dest.local, source);
                                } else if result_chain.contains(&place.local)
                                    || delegation.as_ref().is_some_and(|(.., dlocal, _)| *dlocal == place.local)
                                {
                                    if !result_chain.contains(&place.local) {
                                        result_chain.push(place.local);
                                    }
                                    result_chain.push(dest.local);
                                } else {
                                    return None;
                                }
                            }
                            mir::Rvalue::Aggregate(kind, operands)
                                if dest.local == mir::RETURN_PLACE
                                    && dest.projection.is_empty()
                                    && matches!(**kind, mir::AggregateKind::Adt(..)) =>
                            {
                                if shape.is_some() || delegation.is_some() {
                                    return None;
                                }
                                let mir::AggregateKind::Adt(_, variant, ..) = &**kind else {
                                    return None;
                                };
                                let mut fields = Vec::new();
                                for operand in operands.iter() {
                                    match operand {
                                        mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                                            if !place.projection.is_empty() {
                                                return None;
                                            }
                                            let Some(&input) = input_of.get(&place.local) else {
                                                return None;
                                            };
                                            // rustc can emit Copy for the final
                                            // use of a non-Copy input inside a
                                            // constructor: operationally it is the
                                            // consuming move and the parameter
                                            // drops stay dead. For genuinely Copy
                                            // inputs the drops are glue-free
                                            // anyway, so either way the operand
                                            // discharges the input.
                                            if !consumed.contains(&input) {
                                                consumed.push(input);
                                            }
                                            fields.push(ConstructorField::Input(input.as_usize()));
                                        }
                                        mir::Operand::Constant(constant) => {
                                            // Constants are context-free only
                                            // when both type and value are
                                            // instantiation-independent. An
                                            // unevaluated const — a generic
                                            // const parameter or an associated
                                            // const — can carry a parametric
                                            // value behind a concrete type.
                                            if constant.const_.ty().has_non_region_param()
                                                || !matches!(constant.const_, mir::Const::Val(..))
                                            {
                                                return None;
                                            }
                                            fields.push(ConstructorField::Const(operand.clone()));
                                        }
                                        _ => return None,
                                    }
                                }
                                shape = Some(ConstructorShape {
                                    variant: *variant,
                                    fields,
                                    written_at: position,
                                    arg_count: body.arg_count,
                                });
                            }
                            _ => return None,
                        }
                    }
                    _ => return None,
                }
            }
            match &data.terminator().kind {
                mir::TerminatorKind::Drop { place, .. } => {
                    // Input drops are dead exactly because the input was
                    // consumed — but only when the drop runs at or after the
                    // construction point. Earlier it destroys live content.
                    let constructed_at = shape.as_ref().map(|s| s.written_at)
                        .or(delegation.as_ref().map(|(.., pos)| *pos));
                    let Some(constructed_at) = constructed_at else {
                        return None;
                    };
                    if !place.projection.is_empty() || position < constructed_at {
                        return None;
                    }
                    if !input_of.contains_key(&place.local) {
                        return None;
                    }
                }
                mir::TerminatorKind::Call { func, args, destination, .. } => {
                    if shape.is_some() || delegation.is_some() {
                        return None;
                    }
                    if !destination.projection.is_empty() {
                        return None;
                    }
                    let func_ty = func.ty(&body.local_decls, tcx);
                    let ty::FnDef(callee, _) = *func_ty.kind() else {
                        return None;
                    };
                    delegation = Some((callee, args.iter().map(|arg| arg.node.clone()).collect(), destination.local, position));
                }
                _ => {}
            }
        }
        // The return place must receive the construction: either the direct
        // aggregate write or the delegation result chained through moves.
        if let Some((callee, call_args, dlocal, call_position)) = delegation {
            if shape.is_some() {
                return None;
            }
            // The result chain must end at the return place.
            let chained = result_chain.last().copied() == Some(mir::RETURN_PLACE)
                || dlocal == mir::RETURN_PLACE;
            if !chained {
                return None;
            }
            // Every sized outer input must be consumed into the delegation
            // call operands exactly once per path.
            let mut call_consumed: Vec<mir::Local> = Vec::new();
            let mut operand_sources: Vec<Option<ConstructorField<'tcx>>> = Vec::new();
            for operand in &call_args {
                match operand {
                    mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                        if !place.projection.is_empty() {
                            return None;
                        }
                        let Some(&input) = input_of.get(&place.local) else {
                            return None;
                        };
                        if !call_consumed.contains(&input) {
                            call_consumed.push(input);
                        }
                        operand_sources.push(Some(ConstructorField::Input(input.as_usize())));
                    }
                    mir::Operand::Constant(constant) => {
                        if constant.const_.ty().has_non_region_param()
                            || !matches!(constant.const_, mir::Const::Val(..))
                        {
                            return None;
                        }
                        operand_sources.push(Some(ConstructorField::Const(operand.clone())));
                    }
                    _ => return None,
                }
            }
            let env = ty::TypingEnv::post_analysis(tcx, id);
            for index in 1..=body.arg_count {
                let input_ty = body.local_decls[mir::Local::from_usize(index)].ty;
                if call_consumed.contains(&mir::Local::from_usize(index)) {
                    continue;
                }
                if input_ty.needs_drop(tcx, env) {
                    return None;
                }
            }
            let inner = Self::constructor_shape_fueled(tcx, callee, fuel - 1)?;
            if inner.arg_count != call_args.len() {
                return None;
            }
            // Compose: inner field Input(i) reads the i-th inner parameter,
            // which is the i-th operand of the delegation call — itself an
            // outer input or a zero-sized constant.
            let mut fields = Vec::new();
            for field in &inner.fields {
                match field {
                    ConstructorField::Input(inner_input) => {
                        let source = operand_sources.get(inner_input - 1).cloned().flatten()?;
                        fields.push(source.clone());
                    }
                    ConstructorField::Const(operand) => {
                        fields.push(ConstructorField::Const(operand.clone()));
                    }
                }
            }
            return Some(ConstructorShape {
                variant: inner.variant,
                fields,
                written_at: call_position,
                arg_count: body.arg_count,
            });
        }
        let shape = shape?;
        let env = ty::TypingEnv::post_analysis(tcx, id);
        for index in 1..=shape.arg_count {
            let input_ty = body.local_decls[mir::Local::from_usize(index)].ty;
            if consumed.contains(&mir::Local::from_usize(index)) {
                continue;
            }
            // An input the construction does not use is dropped inside the
            // callee. That effect survives virtualization only when there is
            // no drop glue at all — zero-sized types can still impl Drop.
            if input_ty.needs_drop(tcx, env) {
                return None;
            }
        }
        Some(shape)
    }


    // A shape bearing a closure anywhere inside can never materialize:
    // the closure fields have no Blood text. Such values exist only as
    // virtual fieldwise shapes for dissolution consumers.
    // A type that can carry a closure anywhere inside: directly, through a
    // type parameter, or nested in the generic arguments of an aggregate.
    // The virtual-constructor gate uses this because closure-bearing-ness is
    // structural — the receiver of an adapter chain already hides a closure
    // inside its own fields even when its outer type is fully concrete.
    fn type_may_bear_closure(ty: Ty<'tcx>, depth: usize) -> bool {
        if depth > 6 {
            return true;
        }
        match ty.kind() {
            ty::Closure(..) | ty::Param(_) | ty::Alias(..) | ty::Infer(..) => true,
            ty::Adt(_, args) => args
                .types()
                .any(|inner| Self::type_may_bear_closure(inner, depth + 1)),
            ty::Tuple(types) => types
                .iter()
                .any(|inner| Self::type_may_bear_closure(inner, depth + 1)),
            ty::Ref(_, inner, _) | ty::Slice(inner) | ty::Array(inner, _) => {
                Self::type_may_bear_closure(*inner, depth + 1)
            }
            _ => false,
        }
    }

    fn shape_bears_closure(shape: &MirShape<'tcx>) -> bool {
        match shape {
            MirShape::Closure(..) | MirShape::CallableParam(..) => true,
            MirShape::Adt { fields, .. } | MirShape::Tuple(fields) => {
                fields.iter().any(|field| Self::shape_bears_closure(&field.shape))
            }
            _ => false,
        }
    }

    fn value(&mut self, text: String, ty: Ty<'tcx>) -> MirValue<'tcx> {
        MirValue {
            text,
            ty,
            shape: MirShape::Plain,
        }
    }

    fn scalar_const_value(&mut self, ty: Ty<'tcx>, bits: u128) -> Result<MirValue<'tcx>, String> {
        let width = self
            .lower
            .scalar_width(ty)
            .ok_or_else(|| format!("mir scalar constant {ty}"))?;
        let suffix = self.lower.ty(ty)?;
        let text = self.lower.render_scalar(ty, bits, width, &suffix)?;
        Ok(MirValue {
            text,
            ty,
            shape: MirShape::ScalarConst(bits),
        })
    }

    fn scalar_const(shape: &MirShape<'tcx>) -> Option<u128> {
        match shape {
            MirShape::ScalarConst(bits) => Some(*bits),
            _ => None,
        }
    }

    fn scalar_range(shape: &MirShape<'tcx>) -> Option<(u128, u128)> {
        match shape {
            MirShape::ScalarConst(bits) => Some((*bits, *bits)),
            MirShape::ScalarRange { min, max } => Some((*min, *max)),
            _ => None,
        }
    }

    fn copy_scalar_shape(shape: &MirShape<'tcx>) -> MirShape<'tcx> {
        match shape {
            MirShape::ScalarConst(bits) => MirShape::ScalarConst(*bits),
            MirShape::ScalarRange { min, max } => MirShape::ScalarRange {
                min: *min,
                max: *max,
            },
            MirShape::SliceLen { source, frame } => MirShape::SliceLen {
                source: *source,
                frame: *frame,
            },
            _ => MirShape::Plain,
        }
    }

    fn next_frame() -> usize {
        static NEXT: std::sync::atomic::AtomicUsize = std::sync::atomic::AtomicUsize::new(1);
        NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed)
    }

    // Path-independent unsigned range of a machine operand. A local is used
    // only when it is an immutable input or has exactly one whole write which
    // precedes the use in a dominating block. Mutable borrows/raw pointers
    // invalidate the proof.
    fn abstract_operand_range(
        &mut self,
        operand: &mir::Operand<'tcx>,
        use_loc: (mir::BasicBlock, usize),
        initial_env: &HashMap<mir::Local, MirValue<'tcx>>,
        depth: usize,
    ) -> Option<(u128, u128)> {
        let operand_ty = self.instantiate_ty(operand.ty(&self.body.local_decls, self.tcx()));
        if !matches!(operand_ty.kind(), ty::Uint(_) | ty::Bool) {
            return None;
        }
        match operand {
            mir::Operand::Copy(place) | mir::Operand::Move(place) => {
                if place.projection.is_empty() {
                    self.abstract_local_range(place.local, use_loc, initial_env, depth)
                } else {
                    None
                }
            }
            mir::Operand::Constant(constant) => self
                .eval_constant(constant)
                .ok()
                .and_then(|value| Self::scalar_range(&value.shape)),
            mir::Operand::RuntimeChecks(checks) => {
                let value = u128::from(checks.value(self.tcx().sess));
                Some((value, value))
            }
        }
    }

    fn abstract_local_range(
        &mut self,
        local: mir::Local,
        use_loc: (mir::BasicBlock, usize),
        initial_env: &HashMap<mir::Local, MirValue<'tcx>>,
        depth: usize,
    ) -> Option<(u128, u128)> {
        if depth == 0 {
            return None;
        }
        let is_parameter = local.as_usize() != 0 && local.as_usize() <= self.body.arg_count;
        let mut write = None;
        let mut writes = 0usize;
        for (bb, data) in self.body.basic_blocks.iter_enumerated() {
            for (statement_index, statement) in data.statements.iter().enumerate() {
                let mir::StatementKind::Assign(assign) = &statement.kind else {
                    continue;
                };
                let (dest, rvalue) = &**assign;
                if dest.local == local {
                    if !dest.projection.is_empty() {
                        return None;
                    }
                    writes += 1;
                    write = Some((bb, statement_index, rvalue));
                }
                match rvalue {
                    mir::Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
                        if place.local == local =>
                    {
                        return None
                    }
                    mir::Rvalue::RawPtr(_, place) if place.local == local => return None,
                    _ => (),
                }
            }
            if let mir::TerminatorKind::Call { destination, .. } = &data.terminator().kind
                && destination.local == local
            {
                return None;
            }
        }
        // A parameter's incoming value is usable only if it also passes
        // the alias checks above. An indirect store is not a local assignment.
        if is_parameter {
            if writes != 0 {
                return None;
            }
            return Self::scalar_range(&initial_env.get(&local)?.shape);
        }
        if writes != 1 {
            return None;
        }
        let (write_bb, write_index, rvalue) = write?;
        let (use_bb, use_index) = use_loc;
        let dominators = self.body.basic_blocks.dominators();
        let ordered = if write_bb == use_bb {
            write_index < use_index
        } else {
            dominators.dominates(write_bb, use_bb)
        };
        if !dominators.is_reachable(write_bb)
            || !dominators.is_reachable(use_bb)
            || !ordered
        {
            return None;
        }
        let write_loc = (write_bb, write_index);
        self.abstract_rvalue_range(rvalue, write_loc, initial_env, depth - 1)
    }

    fn abstract_rvalue_range(
        &mut self,
        rvalue: &mir::Rvalue<'tcx>,
        use_loc: (mir::BasicBlock, usize),
        initial_env: &HashMap<mir::Local, MirValue<'tcx>>,
        depth: usize,
    ) -> Option<(u128, u128)> {
        if depth == 0 {
            return None;
        }
        match rvalue {
            mir::Rvalue::Use(operand, _) => {
                self.abstract_operand_range(operand, use_loc, initial_env, depth - 1)
            }
            mir::Rvalue::BinaryOp(op, operands) => {
                let left = self.abstract_operand_range(
                    &operands.0,
                    use_loc,
                    initial_env,
                    depth - 1,
                )?;
                let right = self.abstract_operand_range(
                    &operands.1,
                    use_loc,
                    initial_env,
                    depth - 1,
                )?;
                let constant = |value: bool| {
                    let bits = u128::from(value);
                    Some((bits, bits))
                };
                match op {
                    mir::BinOp::BitAnd => Some((0, left.1.min(right.1))),
                    mir::BinOp::Lt if left.1 < right.0 => constant(true),
                    mir::BinOp::Lt if left.0 >= right.1 => constant(false),
                    mir::BinOp::Le if left.1 <= right.0 => constant(true),
                    mir::BinOp::Le if left.0 > right.1 => constant(false),
                    mir::BinOp::Gt if left.0 > right.1 => constant(true),
                    mir::BinOp::Gt if left.1 <= right.0 => constant(false),
                    mir::BinOp::Ge if left.0 >= right.1 => constant(true),
                    mir::BinOp::Ge if left.1 < right.0 => constant(false),
                    mir::BinOp::Eq if left.1 < right.0 || right.1 < left.0 => constant(false),
                    mir::BinOp::Ne if left.1 < right.0 || right.1 < left.0 => constant(true),
                    mir::BinOp::Eq | mir::BinOp::Ne
                        if left.0 == left.1 && right.0 == right.1 =>
                    {
                        constant((left.0 == right.0) == matches!(op, mir::BinOp::Eq))
                    }
                    _ => None,
                }
            }
            mir::Rvalue::UnaryOp(mir::UnOp::Not, operand) => {
                // Integer complement is not logical negation even when
                // the input is known to be zero or one.
                let ty = operand.ty(&self.body.local_decls, self.tcx());
                if !self.instantiate_ty(ty).is_bool() {
                    return None;
                }
                let value = self.abstract_operand_range(operand, use_loc, initial_env, depth - 1)?;
                if value.0 == value.1 && value.0 <= 1 {
                    let bits = 1 - value.0;
                    Some((bits, bits))
                } else {
                    None
                }
            }
            _ => None,
        }
    }

    fn address_alignment(shape: &MirShape<'tcx>) -> Option<u64> {
        match shape {
            MirShape::BoxAddress { align, .. }
            | MirShape::SliceAddress { align, .. } => Some(*align),
            MirShape::MutSliceAddress { align, .. } => *align,
            _ => None,
        }
    }

    fn shape_has_address(shape: &MirShape<'tcx>) -> bool {
        match shape {
            MirShape::BoxAddress { .. }
            | MirShape::SliceAddress { .. }
            | MirShape::MutSliceAddress { .. }
            | MirShape::AlignConst(_)
            | MirShape::AlignMask(_) => true,
            MirShape::Tuple(fields) => fields.iter().any(|field| Self::shape_has_address(&field.shape)),
            MirShape::Adt { fields, .. } => {
                fields.iter().any(|field| Self::shape_has_address(&field.shape))
            }
            MirShape::FormatArgument(value) => Self::shape_has_address(&value.shape),
            _ => false,
        }
    }

    fn shape_has_layout_constant(shape: &MirShape<'tcx>) -> bool {
        match shape {
            MirShape::AlignConst(_) | MirShape::AlignMask(_) => true,
            MirShape::Tuple(fields) => fields.iter().any(|field| Self::shape_has_layout_constant(&field.shape)),
            MirShape::Adt { fields, .. } => fields.iter().any(|field| Self::shape_has_layout_constant(&field.shape)),
            _ => false,
        }
    }

    // Length provenance refers to MIR locals of the body that produced it.
    // Erase that proof metadata at an inline boundary while keeping the value:
    // the caller may still use the scalar or aggregate, just never the proof.
    fn strip_slice_len_provenance(shape: &MirShape<'tcx>) -> MirShape<'tcx> {
        match shape {
            MirShape::SliceLen { .. } | MirShape::SliceLenEq { .. } => MirShape::Plain,
            MirShape::Tuple(fields) => MirShape::Tuple(
                fields
                    .iter()
                    .map(|field| MirValue {
                        shape: Self::strip_slice_len_provenance(&field.shape),
                        ..field.clone()
                    })
                    .collect(),
            ),
            MirShape::Adt { variant, fields } => MirShape::Adt {
                variant: *variant,
                fields: fields
                    .iter()
                    .map(|field| MirValue {
                        shape: Self::strip_slice_len_provenance(&field.shape),
                        ..field.clone()
                    })
                    .collect(),
            },
            MirShape::FormatArgument(value) => MirShape::FormatArgument(Box::new(MirValue {
                shape: Self::strip_slice_len_provenance(&value.shape),
                ..(**value).clone()
            })),
            MirShape::FormatArgumentDebug(value) => MirShape::FormatArgumentDebug(Box::new(MirValue {
                shape: Self::strip_slice_len_provenance(&value.shape),
                ..(**value).clone()
            })),
            MirShape::Closure(id, args, captures) => MirShape::Closure(
                *id,
                *args,
                captures
                    .iter()
                    .map(|capture| MirValue {
                        shape: Self::strip_slice_len_provenance(&capture.shape),
                        ..capture.clone()
                    })
                    .collect(),
            ),
            _ => shape.clone(),
        }
    }

    // The erased text of a trait object is only valid while the concrete
    // implementor is being consumed by a resolved dispatch. If it reaches the
    // inline boundary, later calls could select a different implementation.
    fn shape_has_erased_dyn(shape: &MirShape<'tcx>) -> bool {
        match shape {
            MirShape::DynConcrete { .. } | MirShape::FormatCallback => true,
            MirShape::Tuple(fields) | MirShape::Adt { fields, .. } => {
                fields.iter().any(|field| Self::shape_has_erased_dyn(&field.shape))
            }
            MirShape::Closure(_, _, captures) => {
                captures.iter().any(|capture| Self::shape_has_erased_dyn(&capture.shape))
            }
            MirShape::FormatArgument(value) | MirShape::FormatArgumentDebug(value) => {
                Self::shape_has_erased_dyn(&value.shape)
            }
            _ => false,
        }
    }

    fn diverging(&mut self, ty: Ty<'tcx>) -> MirValue<'tcx> {
        MirValue {
            text: "assert false".into(),
            ty,
            shape: MirShape::Diverging,
        }
    }

    fn eval_operand(
        &mut self,
        operand: &mir::Operand<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        match operand {
            mir::Operand::Copy(place) | mir::Operand::Move(place) => {
                // An affine alias is never re-initialised inside this
                // frame: moving it inside the dispatch loop is a textual
                // re-move to Blood even when MIR proves the arm executes
                // once. The only sound point is the separated entry
                // prelude of the top-level machine, whose re-execution
                // re-evaluates the machine block as a whole. Anything
                // else refuses rather than emitting invalid Blood.
                // A move inside the dispatch loop chains only when the
                // slot is rewritten on every path that returns to this use:
                // the writing block must dominate the use in the machine
                // CFG. Dominance covers conditionality — a write behind an
                // if never dominates a use outside it — and ordering, since
                // any cyclic path re-enters through dominated blocks.
                // Writes in the separated entry prelude do not count: they
                // execute before the loop, not within each iteration.
                let use_bb = self.machine_current_bb.get();
                let rewrite_proven = self.machine_write_blocks.borrow()
                    .get(&place.local)
                    .is_some_and(|blocks| {
                        let dominators = self.body.basic_blocks.dominators();
                        blocks.iter().any(|wb| *wb == use_bb || dominators.dominates(*wb, use_bb))
                    });
                if self.machine
                    && place.projection.is_empty()
                    && !matches!(self.place_ty_of(operand).kind(), ty::Ref(..))
                    && self.machine_current_cyclic.get()
                    && !rewrite_proven
                    && !(self.depth == 0 && self.machine_in_entry_prelude.get())
                {
                    // A slot never written inside the dispatch loop cannot
                    // chain a move there: Blood reads the second iteration
                    // as a re-move regardless of the single-execution proof
                    // MIR carries. Inputs, hoisted aliases and preamble
                    // constants all share this shape. Copies of genuinely
                    // Copy types duplicate freely and stay exempt.
                    let operand_ty = self.place_ty_of(operand);
                    let duplicates = self.lower.program.types.is_copy(operand_ty)
                        || self.machine_erased_copy(operand_ty, 0);
                    if !duplicates {
                        return Err("machine affine consumption inside dispatch loop".into());
                    }
                }
                if place.projection.is_empty()
                    && let Some((id, closure_args, captures)) =
                        self.closures.borrow().get(&place.local).cloned()
                {
                    return Ok(MirValue {
                        text: String::new(),
                        ty: self.place_ty_of(operand),
                        shape: MirShape::Closure(id, closure_args, captures),
                    });
                }
                // A reborrowed closure forwarded into a nested call: the
                // reborrow local is second-class, its only uses are
                // invocation and forwarding, so the chain resolves to the
                // closure identity itself and the nested frame invokes the
                // same body — exactly the reborrow semantics, since a
                // reborrowed FnMut IS the same callable state.
                if place.projection.is_empty()
                    && self.closure_refs.borrow().contains_key(&place.local)
                    && let Some((id, closure_args, captures)) = self.closure_operand(operand)
                {
                    return Ok(MirValue {
                        text: String::new(),
                        ty: self.place_ty_of(operand),
                        shape: MirShape::Closure(id, closure_args, captures),
                    });
                }
                let value = self.eval_place(*place, env)?;
                // Machine variables outlive a MIR move: a block can run again,
                // so a moved non-Copy value must be duplicated.
                // Shared references are Copy in Rust, but Blood erases them
                // to the referent: the copy question is about the referent.
                if matches!(value.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                    return Ok(value);
                }
                // Virtual closure-bearing values never duplicate: they do
                // not materialise at all, so neither the affine pass-through
                // question nor the clone fallback applies to them. Moving
                // the shape forward unchanged preserves the identity the
                // invocation path resolves.
                if self.machine && Self::shape_bears_closure(&value.shape) {
                    return Ok(value);
                }
                // A structural aggregate move transfers its fields. In
                // particular a mutable-reference field is an alias and can
                // never be cloned merely to satisfy the affine machine
                // representation.
                if self.machine
                    && matches!(&value.shape, MirShape::Tuple(fields) if fields.iter().any(|field| {
                        matches!(field.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                            || matches!(field.shape, MirShape::MutablePlace)
                    }))
                {
                    return Ok(value);
                }
                let copy_ty = match value.ty.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => *inner,
                    _ => value.ty,
                };
                if self.machine
                    && !self.machine_erased_copy(copy_ty, 0)
                    && !copy_ty.is_unit()
                {
                    // An affine move passes through unchanged: MIR move
                    // checking has already proven that the source local is
                    // dead after this point or reinitialized before any
                    // later use on every path, including loop re-entry.
                    // Blood's affine checker verifies the same property on
                    // the emitted machine; non-linear uses surface as a
                    // sound rejection there rather than a silent clone of
                    // the wrong value. Duplication is reserved for values
                    // with a faithful clone.
                    // Type parameters are excluded: a Move operand of a
                    // type that instantiates Copy does not kill its source
                    // in MIR, so passing the text through would diverge on
                    // any later read. Only concrete affine values move.
                    let affine = !matches!(copy_ty.kind(), ty::Param(_) | ty::Alias(..) | ty::Infer(_))
                        && !self.lower.program.types.cloneable_data(copy_ty)
                        && !self.lower.mir_partial_view_mirror(copy_ty);
                    if affine {
                        return Ok(value);
                    }
                    return Ok(MirValue {
                        text: format!("{}.clone()", value.text),
                        ty: value.ty,
                        shape: value.shape,
                    });
                }
                Ok(value)
            }
            mir::Operand::Constant(constant) => self.eval_constant(constant),
            mir::Operand::RuntimeChecks(checks) => {
                // Runtime-check operands are compilation constants. In
                // particular, core::intrinsics::ub_checks() and cfg(ub_checks)
                // are observable and must follow this rustc session exactly.
                let enabled = checks.value(self.tcx().sess);
                Ok(MirValue {
                    text: enabled.to_string(),
                    ty: self.tcx().types.bool,
                    shape: MirShape::ScalarConst(u128::from(enabled)),
                })
            }
        }
    }

    // The only generic alignment constants mirrored symbolically are those
    // inside a shared-slice-to-transparent-wrapper conversion body. Outside
    // that shape there is no Blood representation for a type-dependent
    // alignment, so const evaluation remains conservative.
    fn transparent_slice_conversion_body(&self, wrapper: Ty<'tcx>) -> bool {
        if self.body.arg_count != 1 {
            return false;
        }
        let input = self.instantiate_ty(self.body.local_decls[mir::Local::from_usize(1)].ty);
        let output = self.instantiate_ty(self.body.return_ty());
        let (ty::Ref(_, input_inner, hir::Mutability::Not), ty::Ref(_, output_inner, hir::Mutability::Not)) =
            (input.kind(), output.kind())
        else {
            return false;
        };
        if *output_inner != wrapper {
            return false;
        }
        let ty::Slice(element) = input_inner.kind() else {
            return false;
        };
        super::transparent::transparent_array(self.tcx(), wrapper)
            .is_some_and(|layout| layout.element == *element)
    }

    fn eval_constant(
        &mut self,
        constant: &mir::ConstOperand<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        let tcx = self.tcx();
        let konst: mir::Const<'tcx> = self.instantiate(constant.const_);
        let ty = self.normalize_ty(konst.ty());
        let env = ty::TypingEnv::post_analysis(tcx, self.lower.id);
        if let mir::Const::Unevaluated(unevaluated, _) = konst {
            if let Ok(value) = tcx.const_eval_resolve(env, unevaluated, constant.span) {
                return self.const_value(value, ty);
            }
            if tcx.is_lang_item(unevaluated.def, LangItem::AlignOf)
                && let Some(wrapper) = unevaluated.args.iter().find_map(|arg| arg.as_type())
                && self.transparent_slice_conversion_body(wrapper)
            {
                return Ok(MirValue {
                    text: "()".into(),
                    ty,
                    shape: MirShape::AlignConst(wrapper),
                });
            }
            return self.constant_operation(unevaluated.def, unevaluated.args, ty);
        }
        let value = konst
            .eval(tcx, env, constant.span)
            .map_err(|_| format!("unevaluated mir constant {ty}"))?;
        self.const_value(value, ty)
    }

    // Zero-sized captures without drop glue are transparent to the fused
    // consumption: moving them is a no-op, they carry no data and nothing
    // observable happens at the end of their lifetime. The demonstrated
    // reconstructible shape is the non-capturing closure — ZST by
    // construction, Copy, drop-inert and constructible from nothing — so a
    // capture chain of closures over closures rematerializes exactly. Any
    // other upvar type (including a ZST with Drop, whose destruction is
    // observable, and capturing closures, whose type is not publicly
    // constructible) stays a hard refusal.
    fn zst_transparent_captures(
        &self,
        closure_args: ty::GenericArgsRef<'tcx>,
    ) -> Option<Vec<MirValue<'tcx>>> {
        let upvars = closure_args.as_closure().upvar_tys();
        if upvars.is_empty() {
            return Some(Vec::new());
        }
        let mut captures = Vec::new();
        for ty in upvars.iter() {
            let ty::Closure(id, args) = ty.kind() else {
                return None;
            };
            if !args.as_closure().upvar_tys().is_empty() {
                return None;
            }
            captures.push(MirValue {
                text: String::new(),
                ty,
                shape: MirShape::Closure(*id, *args, Vec::new()),
            });
        }
        Some(captures)
    }

    fn const_value(
        &mut self,
        value: mir::ConstValue,
        ty: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        if let ty::Closure(id, args) = ty.kind()
            && let Some(captures) = self.zst_transparent_captures(args)
        {
            return Ok(MirValue {
                text: String::new(),
                ty,
                shape: MirShape::Closure(*id, *args, captures),
            });
        }
        if ty.is_unit() || self.lower.ty(ty).ok().as_deref() == Some("()") {
            return Ok(self.value("()".into(), ty));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && inner.is_str()
        {
            return Ok(self.value(self.lower.text_literal(value)?, ty));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && let ty::Array(element, count) = inner.kind()
            && count.try_to_target_usize(self.tcx()) == Some(0)
        {
            let element = self.lower.ty(*element)?;
            let name = self.lower.unique_local("baMirEmptyArray".into());
            return Ok(self.value(
                format!("{{ let {name}: [{element}; 0] = []; {name} }}"),
                ty,
            ));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && let ty::Array(element, count) = inner.kind()
            && *element == self.tcx().types.u8
            && let Some(len) = count.try_to_target_usize(self.tcx())
        {
            let (alloc_id, offset) = match value {
                mir::ConstValue::Scalar(scalar) => {
                    let (provenance, offset) = scalar
                        .to_pointer(&self.tcx())
                        .into_pointer_or_addr()
                        .map_err(|_| format!("mir byte array scalar {ty}"))?
                        .prov_and_relative_offset();
                    (provenance.alloc_id(), offset)
                }
                other => return Err(format!("mir indirect byte array {ty}: {other:?}")),
            };
            let GlobalAlloc::Memory(memory) = self.tcx().global_alloc(alloc_id) else {
                return Err(format!("mir shared byte array {ty}"));
            };
            let bytes = memory
                .inner()
                .get_bytes_strip_provenance(
                    &self.tcx(),
                    alloc_range(offset, Size::from_bytes(len)),
                )
                .map_err(|_| format!("mir unreadable byte array {ty}"))?;
            let text = format!(
                "[{}]",
                bytes.iter()
                    .map(|byte| format!("{byte}u8"))
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            return Ok(MirValue {
                text,
                ty,
                shape: MirShape::FormatTemplate(bytes.to_vec()),
            });
        }
        // assert_eq! borrows the expected length from a promoted constant.
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && *inner == self.tcx().types.usize
            && let mir::ConstValue::Scalar(scalar) = value
        {
            let tcx = self.tcx();
            let (provenance, offset) = scalar.to_pointer(&tcx).into_pointer_or_addr()
                .map_err(|_| "mir promoted length pointer")?
                .prov_and_relative_offset();
            let GlobalAlloc::Memory(memory) = tcx.global_alloc(provenance.alloc_id()) else {
                return Err("mir promoted length allocation".into());
            };
            if !memory.inner().provenance().ptrs().is_empty() {
                return Err("mir pointer-bearing promoted length".into());
            }
            let bytes = memory
                .inner()
                .get_bytes_strip_provenance(&tcx, alloc_range(offset, tcx.data_layout.pointer_size()))
                .map_err(|_| "mir promoted length bytes")?;
            let bits = self.lower.decode(bytes);
            let constant = self.scalar_const_value(*inner, bits)?;
            return Ok(MirValue {
                text: constant.text,
                ty,
                shape: constant.shape,
            });
        }
        // A promoted reference to a unit enum constant — `&Ordering::Less` in
        // a comparison is the canonical case — is the enum value read through
        // the pointer: Blood erases the shared reference, so the referent is
        // exactly the operand. The discriminant is decoded from the target
        // allocation with the same layout the direct enum path uses.
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && let ty::Adt(def, _) = inner.kind()
            && def.is_enum()
            && let mir::ConstValue::Scalar(scalar) = value
        {
            let tcx = self.tcx();
            let (provenance, offset) = scalar
                .to_pointer(&tcx)
                .into_pointer_or_addr()
                .map_err(|_| format!("mir enum reference scalar {ty}"))?
                .prov_and_relative_offset();
            let GlobalAlloc::Memory(memory) = tcx.global_alloc(provenance.alloc_id()) else {
                return Err(format!("mir enum reference allocation {ty}"));
            };
            let inner_ty = *inner;
            let bits = if def.variants().len() == 1 {
                0u128
            } else {
                let layout = tcx
                    .layout_of(
                        ty::TypingEnv::post_analysis(tcx, self.lower.id).as_query_input(inner_ty),
                    )
                    .map_err(|_| format!("mir enum reference layout {ty}"))?;
                if layout.size.bits() == 0 {
                    0u128
                } else {
                    let rustc_abi::Variants::Multiple {
                        tag,
                        tag_encoding: TagEncoding::Direct,
                        tag_field,
                        ..
                    } = layout.variants
                    else {
                        return Err(format!("mir enum reference niche {ty}"));
                    };
                    let start = offset.bytes_usize()
                        + layout.fields.offset(tag_field.as_usize()).bytes_usize();
                    let width = tag.size(&tcx).bytes_usize();
                    let bytes = memory
                        .inner()
                        .inspect_with_uninit_and_ptr_outside_interpreter(start..start + width);
                    self.lower.decode(bytes)
                }
            };
            let Some((variant, _)) = def
                .discriminants(tcx)
                .find(|(_, discr)| discr.val == bits)
            else {
                return Err(format!("mir enum reference discriminant {ty}"));
            };
            let variant_def = def.variant(variant);
            if !variant_def.fields.is_empty() {
                return Err(format!("mir enum reference payload {ty}"));
            }
            let text = format!("{}.{}", self.lower.ty(inner_ty)?, ident(variant_def.name));
            return Ok(MirValue {
                text,
                ty: inner_ty,
                shape: MirShape::Adt {
                    variant,
                    fields: Vec::new(),
                },
            });
        }
        if wide_int(ty) {
            let bits = value
                .try_to_bits(Size::from_bits(128))
                .ok_or_else(|| format!("mir scalar constant {ty}"))?;
            return Ok(MirValue {
                text: format!("({}u64, {}u64)", bits as u64, bits >> 64),
                ty,
                shape: MirShape::ScalarConst(bits),
            });
        }
        if let Some(width) = self.lower.scalar_width(ty) {
            let bits = value
                .try_to_bits(Size::from_bits(width))
                .ok_or_else(|| format!("mir scalar constant {ty}"))?;
            return self.scalar_const_value(ty, bits);
        }
        if let ty::Adt(def, _) = ty.kind()
            && def.is_enum()
        {
            self.lower.ty(ty)?;
            let bits = if def.variants().len() == 1 {
                0
            } else {
                let layout = self
                    .tcx()
                    .layout_of(
                        ty::TypingEnv::post_analysis(self.tcx(), self.lower.id).as_query_input(ty),
                    )
                    .map_err(|_| format!("mir enum constant {ty}: {value:?}"))?;
                if layout.size.bits() == 0 {
                    0
                } else if let Some(bits) = value.try_to_bits(layout.size) {
                    bits
                } else {
                    let mir::ConstValue::Indirect { alloc_id, offset } = value else {
                        return Err(format!("mir enum constant {ty}: {value:?}"));
                    };
                    let rustc_abi::Variants::Multiple {
                        tag,
                        tag_encoding: TagEncoding::Direct,
                        tag_field,
                        ..
                    } = layout.variants
                    else {
                        return Err(format!("mir enum niche constant {ty}"));
                    };
                    let GlobalAlloc::Memory(allocation) = self.tcx().global_alloc(alloc_id) else {
                        return Err(format!("mir enum allocation {ty}"));
                    };
                    let start = offset.bytes_usize()
                        + layout.fields.offset(tag_field.as_usize()).bytes_usize();
                    let width = tag.size(&self.tcx()).bytes_usize();
                    let bytes = allocation
                        .inner()
                        .inspect_with_uninit_and_ptr_outside_interpreter(start..start + width);
                    self.lower.decode(bytes)
                }
            };
            let Some((variant, _)) = def
                .discriminants(self.tcx())
                .find(|(_, discr)| discr.val == bits)
            else {
                return Err(format!("mir enum discriminant {ty}"));
            };
            let variant_def = def.variant(variant);
            if !variant_def.fields.is_empty() {
                return Err(format!("mir enum payload constant {ty}"));
            }
            let text = format!("{}.{}", self.lower.ty(ty)?, ident(variant_def.name));
            return Ok(MirValue {
                text,
                ty,
                shape: MirShape::Adt {
                    variant,
                    fields: Vec::new(),
                },
            });
        }
        if let ty::Adt(def, _) = ty.kind()
            && def.is_struct()
        {
            if def.non_enum_variant().fields.is_empty() {
                let name = self.lower.ty(ty)?;
                return Ok(MirValue {
                    text: format!("{name} {{  }}"),
                    ty,
                    shape: MirShape::Adt {
                        variant: rustc_abi::VariantIdx::ZERO,
                        fields: Vec::new(),
                    },
                });
            }
            // rustc can store a newtype constant directly as a scalar.
            // Require that its sole field occupies the complete layout.
            if let mir::ConstValue::Scalar(_) = value
                && let ty::Adt(_, args) = ty.kind()
                && let [field] = def.non_enum_variant().fields.raw.as_slice()
                && self.lower.program.types.is_copy(ty)
                && !self.lower.program.types.is_partial_view(ty)
            {
                let inner = self.instantiate_ty(field.ty(self.tcx(), args).skip_norm_wip());
                let env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                if let Some(width) = self.lower.scalar_width(inner)
                    && let Ok(layout) = self.tcx().layout_of(env.as_query_input(ty))
                    && layout.fields.offset(0) == Size::ZERO
                    && layout.size == Size::from_bits(width)
                    && let Some(bits) = value.try_to_bits(layout.size)
                {
                    let payload = self.scalar_const_value(inner, bits)?;
                    let name = self.lower.ty(ty)?;
                    let types = &self.lower.program.types;
                    if types.name(def.did()).as_ref() != Ok(&name)
                        && types.external_name(def.did()) != name
                    {
                        return Err(format!("mir non-struct scalar representation {ty}"));
                    }
                    return Ok(MirValue {
                        text: format!("{name} {{ {}: {} }}", ident(field.name), payload.text),
                        ty,
                        shape: MirShape::Adt {
                            variant: rustc_abi::VariantIdx::ZERO,
                            fields: vec![payload],
                        },
                    });
                }
            }
            let mir::ConstValue::Indirect { alloc_id, offset } = value else {
                return Err(format!("mir struct constant {ty}"));
            };
            let GlobalAlloc::Memory(allocation) = self.tcx().global_alloc(alloc_id) else {
                return Err(format!("mir struct allocation {ty}"));
            };
            return self.allocation_value(ty, allocation.inner(), offset.bytes_usize());
        }
        Err(format!("mir constant type {ty}"))
    }

    fn allocation_value(
        &mut self,
        ty: Ty<'tcx>,
        allocation: &rustc_middle::mir::interpret::Allocation,
        start: usize,
    ) -> Result<MirValue<'tcx>, String> {
        if ty.is_unit() {
            return Ok(self.value("()".into(), ty));
        }
        if let Some(width) = self.lower.scalar_width(ty) {
            let bytes = allocation.inspect_with_uninit_and_ptr_outside_interpreter(
                start..start + (width / 8) as usize,
            );
            let suffix = self.lower.ty(ty)?;
            let text = self
                .lower
                .render_scalar(ty, self.lower.decode(bytes), width, &suffix)?;
            return Ok(self.value(text, ty));
        }
        let ty::Adt(def, args) = ty.kind() else {
            return Err(format!("mir allocation type {ty}"));
        };
        self.lower.ty(ty)?;
        let env = if ty.has_non_region_param() {
            ty::TypingEnv::post_analysis(self.tcx(), self.lower.id)
        } else {
            ty::TypingEnv::fully_monomorphized()
        };
        let layout = self
            .tcx()
            .layout_of(env.as_query_input(ty))
            .map_err(|_| format!("mir allocation layout {ty}"))?;
        let variant = match layout.variants {
            rustc_abi::Variants::Single { index } => index,
            rustc_abi::Variants::Multiple {
                tag,
                tag_encoding: TagEncoding::Direct,
                tag_field,
                ..
            } => {
                let offset = start + layout.fields.offset(tag_field.as_usize()).bytes_usize();
                let width = tag.size(&self.tcx()).bytes_usize();
                let bytes = allocation
                    .inspect_with_uninit_and_ptr_outside_interpreter(offset..offset + width);
                let bits = self.lower.decode(bytes);
                let Some((variant, _)) = def
                    .discriminants(self.tcx())
                    .find(|(_, discr)| discr.val == bits)
                else {
                    return Err(format!("mir allocation discriminant {ty}"));
                };
                variant
            }
            _ => return Err(format!("mir allocation variants {ty}")),
        };
        let variant_def = def.variant(variant);
        let type_name = self.lower.ty(ty)?;
        if variant_def.fields.is_empty() {
            let text = if def.is_struct() {
                format!("{type_name} {{  }}")
            } else {
                format!(
                    "{}.{}",
                    Self::constructor_path(&type_name),
                    ident(variant_def.name)
                )
            };
            return Ok(MirValue {
                text,
                ty,
                shape: MirShape::Adt {
                    variant,
                    fields: Vec::new(),
                },
            });
        }
        if def.is_enum() {
            return Err(format!("mir allocation enum payload {ty}"));
        }
        let mut values = Vec::new();
        let mut rendered = Vec::new();
        for (index, field) in variant_def.fields.iter_enumerated() {
            let field_ty = self.instantiate_ty(field.ty(self.tcx(), args).skip_norm_wip());
            let offset = start + layout.fields.offset(index.as_usize()).bytes_usize();
            let value = self.allocation_value(field_ty, allocation, offset)?;
            rendered.push(format!("{}: {}", ident(field.name), value.text));
            values.push(value);
        }
        let variant_name = ident(variant_def.name);
        let text = if def.is_struct() {
            format!("{type_name} {{ {} }}", rendered.join(", "))
        } else {
            format!(
                "{}.{variant_name} {{ {} }}",
                Self::constructor_path(&type_name),
                rendered.join(", ")
            )
        };
        Ok(MirValue {
            text,
            ty,
            shape: MirShape::Adt {
                variant,
                fields: values,
            },
        })
    }

    // The MIR form of an associated const through a type parameter. Blood has
    // no associated consts, so use the same zero-argument trait operation as
    // the HIR constant lowering.
    fn caller_has_param_trait(&self, owner: DefId, param: ty::ParamTy) -> bool {
        self.tcx()
            .param_env(self.lower.id)
            .caller_bounds()
            .filter_map(|clause| clause.as_trait_clause())
            .map(|clause| clause.skip_binder())
            .any(|bound| {
                bound.def_id() == owner
                    && matches!(bound.self_ty().kind(), ty::Param(have) if have.index == param.index)
            })
    }

    fn constant_operation(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        ty: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        let tcx = self.tcx();
        let const_trait = tcx
            .trait_of_assoc(id)
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let self_ty = args
            .iter()
            .find_map(|arg| arg.as_type())
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        if self.lower.component_ops.is_some() {
            let value = self.lower.component_arg(id, self_ty, ComponentKind::Constant)?;
            return Ok(self.value(value, ty));
        }
        // Use the same associated-item identity and operation name as
        // HIR. A projected constant belongs to the projected implementor,
        // not to the root parameter's trait.
        if matches!(self_ty.kind(), ty::Alias(..))
            && self.mir_trait_bound_proven(const_trait, self_ty)
        {
            let text = self.lower.constant_operation(id, args)?;
            return Ok(self.value(text, ty));
        }
        let ty::Param(param) = self_ty.kind() else {
            return Err(format!("generic constant {}", tcx.def_path_str(id)));
        };
        if !self.caller_has_param_trait(const_trait, *param) {
            return Err(format!("generic constant {}", tcx.def_path_str(id)));
        }
        let implementor = type_param_name(param.name, param.index);
        let owner = const_trait;
        let output = self
            .lower
            .program
            .types
            .in_trait(owner, |types| types.signature_type(ty))?;
        let constant = tcx.item_name(id).to_string();
        self.lower.operations.push(Operation {
            owner,
            method: id,
            name: constant.clone(),
            declaration: format!("fn {constant}() -> {output}"),
            result: output,
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: true,
            projection: None,
            method_types: Vec::new(),
            concrete_witness: false,
            nested_witness: None,
            byte_buffer_args: Vec::new(),
        });
        let owner_name = trait_name(tcx, owner);
        Ok(self.value(format!("{owner_name}.{constant}<{implementor}>()"), ty))
    }

    // rustc borrows a box through a temporary no-retag copy, followed by
    // BoxDerefTransmute. Only expose the data of a plain boxed slice.
    fn boxed_slice(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !def.is_box() || !self.lower.program.types.global_allocator(args) {
            return None;
        }
        let inner = args.type_at(0);
        let ty::Slice(element) = inner.kind() else {
            return None;
        };
        (element.is_primitive() && self.lower.program.types.is_copy(*element)).then_some(inner)
    }

    fn eval_place(
        &mut self,
        place: mir::Place<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        let mut value = if let Some(target) = self.aliases.borrow().get(&place.local) {
            let shape = self
                .alias_shapes
                .borrow()
                .get(&place.local)
                .cloned()
                .unwrap_or(MirShape::MutablePlace);
            MirValue {
                text: target.clone(),
                ty: self.instantiate_ty(self.body.local_decls[place.local].ty),
                shape,
            }
        } else {
            let mut base = env
                .get(&place.local)
                .cloned()
                .ok_or_else(|| {
                    format!(
                        "uninitialized mir local _{}: {}",
                        place.local.as_usize(),
                        self.body.local_decls[place.local].ty
                    )
                })?;
            if self.option_wrapped.borrow().contains(&place.local) {
                // A parametric payload has no projectable structure: any
                // projection of the wrapped slot is unproven and refuses
                // rather than reading the raw Option representation.
                if !place.projection.is_empty() {
                    return Err("machine projected option slot".into());
                }
                if matches!(base.shape, MirShape::Plain) {
                    base.text = self.wrap_option_read(place.local, &base.text);
                }
            }
            base
        };
        for elem in place.projection {
            value = self.project(value, elem, env)?;
        }
        Ok(value)
    }

    fn partial_update_operand(
        &self,
        operand: &mir::Operand<'tcx>,
        owner_ty: Ty<'tcx>,
        field_index: usize,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> bool {
        let (mir::Operand::Move(place) | mir::Operand::Copy(place)) = operand else {
            return false;
        };
        if place.projection.len() != 1 {
            return false;
        }
        if !matches!(
            place.projection[0],
            mir::PlaceElem::Field(field, _) if field.as_usize() == field_index
        ) {
            return false;
        }
        if self.local_ty(place.local) != owner_ty || self.assignments(place.local) != 1 {
            return false;
        }
        let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
        !owner_ty.needs_drop(self.tcx(), typing_env)
            || env.get(&place.local).is_some_and(|owner| {
                owner.ty == owner_ty && matches!(owner.shape, MirShape::EmptyPartial)
            })
    }

    fn representation_empty_mir_value(&self, value: &MirValue<'tcx>) -> bool {
        match &value.shape {
            MirShape::Adt { variant, fields } if fields.is_empty() => {
                let ty::Adt(def, _) = value.ty.kind() else {
                    return false;
                };
                self.tcx().is_lang_item(def.did(), LangItem::Option)
                    && self.tcx().is_lang_item(def.variant(*variant).def_id, LangItem::OptionNone)
            }
            MirShape::Tuple(parts) => {
                matches!(value.ty.kind(), ty::Tuple(types) if types.len() == parts.len())
                    && parts.iter().all(|part| self.representation_empty_mir_value(part))
            }
            MirShape::Plain => value.ty.is_unit(),
            _ => false,
        }
    }

    fn representation_empty_mir_operand(
        &mut self,
        operand: &mir::Operand<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> bool {
        self.eval_operand(operand, env)
            .is_ok_and(|value| self.representation_empty_mir_value(&value))
    }

    fn partial_view_field_inclusion(
        &self,
        ty: Ty<'tcx>,
        variant: rustc_abi::VariantIdx,
    ) -> Option<Vec<bool>> {
        let payload = if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
            *inner
        } else {
            self.lower.program.types.shared_handle_target(ty).unwrap_or(ty)
        };
        let ty::Adt(def, _) = payload.kind() else {
            return None;
        };
        if self.lower.program.types.names.contains_key(&def.did()) {
            return None;
        }
        let view = self.lower.program.types.views.get(&def.did())?;
        Some(
            def.variant(variant)
                .fields
                .iter()
                .map(|field| view.fields.contains_key(&field.name))
                .collect(),
        )
    }

    fn project(
        &mut self,
        mut value: MirValue<'tcx>,
        elem: mir::PlaceElem<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        match elem {
            mir::PlaceElem::Deref => {
                if let MirShape::SliceAddress { element, width, .. } = value.shape {
                    let ty::RawPtr(wrapper, hir::Mutability::Not) = *value.ty.kind() else {
                        return Err("mir shared slice address".into());
                    };
                    let layout = super::transparent::transparent_array(self.tcx(), wrapper)
                        .filter(|layout| layout.element == element && layout.width == width)
                        .filter(|_| self.lower.program.types.is_copy(wrapper))
                        .ok_or("mir shared slice wrapper layout")?;
                    let text = self.lower.transparent_array_value(layout, value.text)?;
                    return Ok(self.value(text, wrapper));
                }
                if matches!(value.shape, MirShape::BoxDeref) {
                    value.shape = MirShape::Plain;
                    Ok(value)
                } else if let MirShape::BoxAddress { target, box_text, dereferenceable, .. } = value.shape.clone() {
                    if !dereferenceable {
                        return Err("mir observable address dereference".into());
                    }
                    value.ty = target;
                    value.text = format!("({box_text}).get()");
                    value.shape = MirShape::Plain;
                    Ok(value)
                } else if let ty::Ref(_, inner, _) = value.ty.kind() {
                    value.ty = *inner;
                    Ok(value)
                } else if let Some(target) = self.lower.program.types.boxed_value(value.ty) {
                    // std.Box exposes immutable payload reads through get(). The
                    // payload is structural cloneable data, so copying it for a
                    // read has no observable effect beyond time and memory.
                    value.ty = target;
                    value.text = format!("({}).get()", value.text);
                    Ok(value)
                } else if let Some(target) = self.lower.program.types.shared_handle_target(value.ty)
                    && target.ty_adt_def().is_some_and(|def| {
                        self.lower.program.types.views.contains_key(&def.did())
                            && !self.lower.program.types.names.contains_key(&def.did())
                    })
                {
                    // A projected Arc field is stored as the pointee view, so
                    // its compiler-generated Deref is representation identity.
                    value.ty = target;
                    Ok(value)
                } else {
                    Err(format!(
                        "mir non-reference dereference {} of {}",
                        value.text, value.ty
                    ))
                }
            }
            mir::PlaceElem::Field(field, field_ty) => {
                let field_ty = self.instantiate(field_ty);
                if let MirShape::ControlFlowOptionVariant(variant) = value.shape {
                    let ty::Adt(def, _) = value.ty.kind() else {
                        return Err("mir control-flow payload base".into());
                    };
                    let variant_def = def.variant(variant);
                    if !self
                        .tcx()
                        .is_lang_item(variant_def.def_id, LangItem::ControlFlowContinue)
                        || field.as_usize() != 0
                    {
                        return Err("mir control-flow payload field".into());
                    }
                    let binder = self.lower.unique_local("baMirTryPayload".to_owned());
                    return Ok(self.value(
                        format!(
                            "(match {} {{ .Some({binder}) => {binder}, .None => {{ assert false }} }})",
                            self.machine_duplicated_text(&value)?
                        ),
                        field_ty,
                    ));
                }
                if let MirShape::EnumVariant(variant) = value.shape {
                    let ty::Adt(def, _) = value.ty.kind() else {
                        return Err("mir enum payload base".into());
                    };
                    let is_option = self.tcx().is_lang_item(def.did(), LangItem::Option);
                    let is_result = crate::types::result_parts(self.tcx(), value.ty).is_some();
                    let variant_def = def.variant(variant);
                    if field.as_usize() >= variant_def.fields.len() {
                        return Err("mir enum payload field".into());
                    }
                    if is_option && variant_def.name.as_str() != "Some" {
                        return Err("mir enum payload variant".into());
                    }
                    let binder = self.lower.unique_local(format!(
                        "baMirPayload{}",
                        field.as_usize()
                    ));
                    let variant_name = ident(variant_def.name);
                    let some = if is_option || is_result {
                        format!(".{variant_name}({binder})")
                    } else {
                        format!(
                            ".{variant_name} {{ {}: {binder} }}",
                            ident(variant_def.fields[field].name)
                        )
                    };
                    let none = if is_option {
                        ".None".to_owned()
                    } else if is_result {
                        let other = if variant_name == "Ok" { "Err" } else { "Ok" };
                        format!(".{other}(_)")
                    } else {
                        "_".to_owned()
                    };
                    let subject = if self.fmt_tail {
                        self.fmt_copy_subject(&value)?
                    } else {
                        self.machine_duplicated_text(&value)?
                    };
                    return Ok(self.value(
                        format!(
                            "(match {} {{ {some} => {binder}, {none} => {{ assert false }} }})",
                            subject
                        ),
                        field_ty,
                    ));
                }

                match value.shape.clone() {
                    MirShape::Tuple(fields) => fields
                        .get(field.as_usize())
                        .cloned()
                        .ok_or_else(|| "mir tuple projection".into()),
                    MirShape::Adt { fields, variant } => {
                        let index = if let Some(included) =
                            self.partial_view_field_inclusion(value.ty, variant)
                        {
                            let rust_index = field.as_usize();
                            if !included.get(rust_index).copied().unwrap_or(false) {
                                return Err("mir unrepresented partial field projection".into());
                            }
                            included[..rust_index].iter().filter(|present| **present).count()
                        } else {
                            field.as_usize()
                        };
                        fields
                            .get(index)
                            .cloned()
                            .ok_or_else(|| "mir adt projection".into())
                    }
                    MirShape::FixedSlice(_)
                    | MirShape::SliceAddress { .. }
                    | MirShape::MutSliceAddress { .. } => Err("mir slice field".into()),
                    MirShape::BoxStorage(_) | MirShape::BoxDeref | MirShape::BoxAddress { .. } => {
                        Err("mir box pointer field".into())
                    }
                    MirShape::Plain if value.ty.is_box() => {
                        // rustc represents a Box dereference using the first
                        // storage field and a BoxDerefTransmute. Check that
                        // field against the instantiated language-item type.
                        if !self.machine
                            && field.as_usize() == 0
                            && let Some(target) = self.lower.program.types.boxed_value(value.ty)
                            && let ty::Adt(def, args) = value.ty.kind()
                            && let Some(storage) = def.non_enum_variant().fields.get(field)
                            && storage.ty(self.tcx(), args).skip_normalization() == field_ty
                        {
                            let env = if target.has_non_region_param() {
                                ty::TypingEnv::post_analysis(self.tcx(), self.lower.id)
                            } else {
                                ty::TypingEnv::fully_monomorphized()
                            };
                            let layout = self
                                .tcx()
                                .layout_of(env.as_query_input(target))
                                .map_err(|_| "mir box payload layout".to_owned())?;
                            let align = layout.align.abi.bytes().max(1);
                            return Ok(MirValue {
                                text: String::new(),
                                ty: field_ty,
                                shape: MirShape::BoxAddress {
                                    target,
                                    box_text: value.text,
                                    align,
                                    dereferenceable: true,
                                },
                            });
                        }
                        let inner = self.boxed_slice(value.ty).ok_or("mir opaque box")?;
                        if field.as_usize() != 0 || self.machine {
                            return Err("mir box storage".into());
                        }
                        // The compiler can copy this projection into a temporary
                        // before the pointer cast. The Blood field is the slice.
                        Ok(MirValue {
                            text: value.text,
                            ty: field_ty,
                            shape: MirShape::BoxStorage(inner),
                        })
                    }
                    MirShape::EnumVariant(_) => Err("mir enum payload projection".into()),
                    MirShape::ControlFlowOption | MirShape::ControlFlowOptionVariant(_) => {
                        Err("mir undowncast control-flow projection".into())
                    }
                    MirShape::Closure(..) => Err("mir closure projection".into()),
                    MirShape::CallableParam(..) => Err("mir callable projection".into()),
                    MirShape::LocalTail(_)
                    | MirShape::FormatArgument(_)
                    | MirShape::FormatArgumentDebug(_)
                    | MirShape::FormatTemplate(_)
                    | MirShape::FormattedText
                    | MirShape::FormatArgumentsText => Err("mir format projection".into()),
                    MirShape::DynConcrete { .. } | MirShape::FormatCallback =>
                        Err("mir trait object projection".into()),
                    MirShape::AlignConst(_) | MirShape::AlignMask(_) => {
                        Err("mir layout constant projection".into())
                    }
                    MirShape::ScalarConst(_)
                    | MirShape::ScalarRange { .. }
                    | MirShape::SliceLen { .. }
                    | MirShape::SliceLenEq { .. }
                    | MirShape::EnumTag { .. }
                    | MirShape::Diverging
                    | MirShape::Plain
                    | MirShape::EmptyPartial
                    | MirShape::ScalarCapture
                    | MirShape::MutablePlace => {
                        let access = if self.lower.program.types.integer_range(value.ty) {
                            format!("({}).{}", value.text, field.as_usize())
                        } else {
                            match value.ty.kind() {
                                ty::Tuple(fields) if fields.len() == 1 => {
                                    format!("({}).field0", value.text)
                                }
                                ty::Tuple(_) => format!("({}).{}", value.text, field.as_usize()),
                                ty::Adt(def, _) if self.tcx().is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                                    // A Blood vector exposes no Rust storage fields.
                                    return Err("mir vector storage field".into());
                                }
                                ty::Adt(def, _) => {
                                    let variant = def.non_enum_variant();
                                    if let Some(included) = self.partial_view_field_inclusion(
                                        value.ty,
                                        rustc_abi::VariantIdx::ZERO,
                                    ) {
                                        if !included.get(field.as_usize()).copied().unwrap_or(false) {
                                            return Err("mir unrepresented partial field projection".into());
                                        }
                                    }
                                    let Some(field_def) = variant.fields.get(field) else {
                                        return Err("mir field projection".into());
                                    };
                                    format!("({}).{}", value.text, ident(field_def.name))
                                }
                                _ => {
                                    return Err(format!(
                                        "mir field base {:?} kind {:?}",
                                        value.text,
                                        value.ty.kind()
                                    ));
                                }
                            }
                        };
                        let mut projected = self.value(access, field_ty);
                        if matches!(value.shape, MirShape::MutablePlace) {
                            // A field projection of an exclusive place is
                            // still that same place, not a snapshot of the
                            // whole owner.
                            projected.shape = MirShape::MutablePlace;
                        }
                        Ok(projected)
                    }
                }
            }
            mir::PlaceElem::Downcast(_, variant) => match value.shape.clone() {
                MirShape::Adt { variant: have, .. } if have == variant => Ok(value),
                MirShape::ControlFlowOption => {
                    value.shape = MirShape::ControlFlowOptionVariant(variant);
                    Ok(value)
                }
                MirShape::Plain => {
                    value.shape = MirShape::EnumVariant(variant);
                    Ok(value)
                }
                _ => Err(format!("mir enum downcast {} {}", value.text, value.ty)),
            },
            mir::PlaceElem::Index(local) => {
                let index = env
                    .get(&local)
                    .cloned()
                    .ok_or_else(|| "mir index local".to_string())?;
                if Self::shape_has_address(&index.shape) {
                    return Err("mir observable address index".into());
                }
                let elem_ty = match value.ty.kind() {
                    ty::Slice(elem) | ty::Array(elem, _) => *elem,
                    ty::Adt(def, args)
                        if self
                            .tcx()
                            .is_diagnostic_item(rustc_span::sym::Vec, def.did()) =>
                    {
                        args.type_at(0)
                    }
                    _ => return Err("mir index base".into()),
                };
                // Bounds checking in MIR is a separate Assert terminator, so
                // the read itself is exact with Blood indexing.
                Ok(self.value(format!("({})[{}]", value.text, index.text), elem_ty))
            }
            mir::PlaceElem::ConstantIndex { offset, from_end, .. } => {
                let elem_ty = match value.ty.kind() {
                    ty::Slice(elem) | ty::Array(elem, _) => *elem,
                    _ => return Err("mir constant index base".into()),
                };
                if from_end {
                    // A suffix pattern measures its offset from the end. Bind
                    // the view once for both the length and the actual read.
                    let view = self.lower.unique_local("baMirSuffix".into());
                    let element = self.lower.ty(elem_ty)?;
                    let text = block(&[
                        format!("let {view}: [{element}] = {}", value.text),
                        format!("{view}[{view}.len() - {offset}u64]"),
                    ]);
                    return Ok(self.value(text, elem_ty));
                }
                Ok(self.value(format!("({})[{}]", value.text, offset), elem_ty))
            }
            _ => Err("mir place projection".into()),
        }
    }

    // `ControlFlow<Option<!>, T>` is the internal compiler form produced by
    // `Option` try propagation. Inside one inline machine it is represented
    // exactly as `Option<T>`: Continue is Some and Break is None. This shape
    // never crosses the machine boundary.
    fn control_flow_option_output(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !def.is_enum() || def.variants().len() != 2 {
            return None;
        }
        let zero = def.variant(rustc_abi::VariantIdx::ZERO);
        let one = def.variant(rustc_abi::VariantIdx::from_u32(1));
        let continue_break = self
            .tcx()
            .is_lang_item(zero.def_id, LangItem::ControlFlowContinue)
            && self
                .tcx()
                .is_lang_item(one.def_id, LangItem::ControlFlowBreak);
        let break_continue = self
            .tcx()
            .is_lang_item(zero.def_id, LangItem::ControlFlowBreak)
            && self
                .tcx()
                .is_lang_item(one.def_id, LangItem::ControlFlowContinue);
        if !continue_break && !break_continue {
            return None;
        }
        let residual = args.type_at(0);
        let ty::Adt(option_def, option_args) = residual.kind() else {
            return None;
        };
        if !self.tcx().is_lang_item(option_def.did(), LangItem::Option)
            || !option_args.type_at(0).is_never()
        {
            return None;
        }
        Some(args.type_at(1))
    }

    // Rust Copy does not survive reference erasure: `Option<&str>` is Copy
    // in Rust, but its Blood value is `Option<str>` and therefore affine.
    // Recurse through the erased shared-reference representation before
    // deciding whether a machine value can be duplicated for free.
    fn machine_erased_copy(&self, ty: Ty<'tcx>, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        if let Some(output) = self.control_flow_option_output(ty) {
            return self.machine_erased_copy(output, depth + 1);
        }
        match ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => {
                self.machine_erased_copy(*inner, depth + 1)
            }
            ty::Ref(..) | ty::Str | ty::Slice(_) => false,
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.machine_erased_copy(field, depth + 1)),
            // A symbolic length uses Vec even for Copy elements.
            ty::Array(inner, size) => {
                !matches!(size.kind(), ty::ConstKind::Param(_))
                    && self.machine_erased_copy(*inner, depth + 1)
            }
            ty::Adt(def, args) if self.tcx().is_lang_item(def.did(), LangItem::Option) => {
                self.machine_erased_copy(args.type_at(0), depth + 1)
            }
            _ => !ty.walk().any(|part| {
                part.as_type()
                    .is_some_and(|part| matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Not)))
            }) && self.lower.program.types.is_copy(ty),
        }
    }

    // Append-only dynamic formatting can test the same enum in several
    // residual branches. Rust reached that representation through a Copy (or
    // an immutable borrow of a Copy enum), so duplicating it is exact; Blood
    // still requires each duplicated ADT value to state the copy explicitly.
    fn fmt_copy_subject(&self, value: &MirValue<'tcx>) -> Result<String, String> {
        let ty = value.ty.peel_refs();
        if self.lower.program.types.is_copy(ty) {
            return Ok(format!("{}.clone()", value.text));
        }
        self.machine_duplicated_text(value)
    }

    // Machine blocks are a loop, so even a value that MIR moves once must be
    // duplicated when it is stored into an aggregate or seeded into a nested
    // machine. Only structural immutable data can be duplicated exactly; a
    // handwritten Clone or destructor would make the extra copy observable.
    fn machine_duplicated_text(&self, value: &MirValue<'tcx>) -> Result<String, String> {
        // Closure values carry no text: they live in the closure table. Any
        // materialization depending on their text would emit malformed
        // Blood, so it is a hard failure rather than silent corruption.
        if value.text.is_empty()
            && match &value.shape {
                MirShape::Closure(..) => true,
                MirShape::Adt { fields, .. } => !fields.is_empty(),
                MirShape::Tuple(parts) => !parts.is_empty(),
                _ => false,
            }
        {
            return Err("machine materialized virtual value".into());
        }
        if !(self.machine || self.fmt_tail) || value.ty.is_unit() {
            return Ok(value.text.clone());
        }
        if matches!(value.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
            return Ok(value.text.clone());
        }
        let copy_ty = if let Some(output) = self.control_flow_option_output(value.ty) {
            output
        } else {
            match value.ty.kind() {
                ty::Ref(_, inner, hir::Mutability::Not) => *inner,
                _ => value.ty,
            }
        };
        if self.machine_erased_copy(copy_ty, 0) {
            return Ok(value.text.clone());
        }
        let env = self
            .lower
            .program
            .types
            .typing_env
            .borrow()
            .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
        if matches!(copy_ty.kind(), ty::Param(_))
            || !copy_ty.is_freeze(self.tcx(), env)
            || (!self.lower.program.types.cloneable_data(copy_ty)
                && !self.lower.mir_partial_view_mirror(copy_ty))
            || self.lower.handwritten_clone(copy_ty)
        {
            return Err(format!("machine affine value {}", value.ty));
        }
        Ok(format!("{}.clone()", value.text))
    }

    fn eval_rvalue(
        &mut self,
        value: &mir::Rvalue<'tcx>,
        dest_ty: Ty<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        match value {
            mir::Rvalue::Use(operand, _) => self.eval_operand(operand, env),
            mir::Rvalue::Repeat(operand, _) if self.machine => {
                let ty::Array(element, size) = *dest_ty.kind() else {
                    return Err("machine repeat type".into());
                };
                if !element.is_primitive() || wide_int(element) {
                    return Err("machine repeat element".into());
                }
                let value = self.eval_operand(operand, env)?;
                let text = if let ty::ConstKind::Param(length) = size.kind() {
                    let name = type_param_name(length.name, length.index);
                    format!("Vec.filled(BaConst_usize.value<{name}>(), {})", value.text)
                } else {
                    let count = size
                        .try_to_target_usize(self.tcx())
                        .filter(|&n| n <= 64)
                        .ok_or("machine repeat length")?;
                    format!("[{}]", vec![value.text; count as usize].join(", "))
                };
                Ok(self.value(text, dest_ty))
            }
            mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place) => {
                // Blood erases shared references. The erasure copies the
                // referent in machine mode, where a variable can be read
                // again after the borrow ends.
                let value = self.eval_place(*place, env)?;
                if Self::shape_has_address(&value.shape) {
                    return Err("mir observable address reference".into());
                }
                let text = if self.machine
                    && !self.machine_erased_copy(value.ty, 0)
                    && !value.ty.is_unit()
                    && !matches!(value.ty.kind(), ty::Ref(..) | ty::Slice(_) | ty::Str)
                {
                    if matches!(value.ty.kind(), ty::Param(_)) {
                        return Err("machine borrow of type parameter".into());
                    }
                    self.machine_duplicated_text(&value)?
                } else {
                    value.text
                };
                // Keep exactly one Rust reference layer for later dereferences,
                // but retain the concrete referent recovered at the call-site
                // coercion. The formal object type would otherwise erase the
                // implementation whose MIR value is actually being inlined.
                if !self.machine {
                    let ty = if matches!(value.shape, MirShape::DynConcrete { .. }) {
                        Ty::new_imm_ref(self.tcx(), self.tcx().lifetimes.re_erased, value.ty)
                    } else {
                        dest_ty
                    };
                    return Ok(MirValue { text, ty, ..value });
                }
                Ok(MirValue {
                    text,
                    ty: dest_ty,
                    shape: value.shape,
                })
            }
            mir::Rvalue::Discriminant(place) => {
                let base = self.eval_place(*place, env)?;
                if matches!(
                    base.shape,
                    MirShape::ControlFlowOption | MirShape::ControlFlowOptionVariant(_)
                ) {
                    let ty = base.ty.discriminant_ty(self.tcx());
                    let width = self.lower.scalar_width(ty).ok_or("mir discriminant type")?;
                    let suffix = self.lower.ty(ty)?;
                    let zero = self.lower.render_scalar(ty, 0, width, &suffix)?;
                    let one = self.lower.render_scalar(ty, 1, width, &suffix)?;
                    return Ok(self.value(
                        format!(
                            "(match {} {{ .Some(_) => {zero}, .None => {one} }})",
                            base.text
                        ),
                        ty,
                    ));
                }
                let ty::Adt(def, _) = base.ty.kind() else {
                    return Err("mir discriminant base".into());
                };
                let ty = base.ty.discriminant_ty(self.tcx());
                if self.fmt_tail
                    && def.is_enum()
                    && let MirShape::Adt { variant, .. } = base.shape
                {
                    let tag = def.discriminant_for_variant(self.tcx(), variant);
                    return self.scalar_const_value(ty, tag.val);
                }
                let width = self.lower.scalar_width(ty).ok_or("mir discriminant type")?;
                let suffix = self.lower.ty(ty)?;
                let mut arms = Vec::new();
                for (index, discr) in def.discriminants(self.tcx()) {
                    let variant = def.variant(index);
                    let pattern = if variant.fields.is_empty() {
                        format!(".{}", ident(variant.name))
                    } else if self.tcx().is_lang_item(def.did(), LangItem::Option)
                        || crate::types::result_parts(self.tcx(), base.ty).is_some()
                    {
                        format!(".{}(_)", ident(variant.name))
                    } else {
                        format!(".{} {{ .. }}", ident(variant.name))
                    };
                    let value = self.lower.render_scalar(ty, discr.val, width, &suffix)?;
                    arms.push(format!("{pattern} => {value}"));
                }
                let base_text = base.text.clone();
                let subject = if self.fmt_tail {
                    self.fmt_copy_subject(&base)?
                } else {
                    base.text.clone()
                };
                let allowed = self
                    .enum_constraints
                    .iter()
                    .rev()
                    .find(|(text, base_ty, _)| *text == base_text && *base_ty == base.ty)
                    .map(|(_, _, allowed)| allowed.clone());
                Ok(MirValue {
                    text: format!("(match {} {{ {} }})", subject, arms.join(", ")),
                    ty,
                    shape: MirShape::EnumTag {
                        base_text,
                        base_ty: base.ty,
                        allowed,
                    },
                })
            }
            mir::Rvalue::BinaryOp(op, operands) => {
                let (left_operand, right_operand) = &**operands;
                let left = self.eval_operand(left_operand, env)?;
                let right = self.eval_operand(right_operand, env)?;
                let slice_len_eq = if matches!(op, mir::BinOp::Eq) {
                    [(&left, &right), (&right, &left)]
                        .into_iter()
                        .find_map(|(length, width)| {
                            if let MirShape::SliceLen { source, frame } = length.shape
                                && frame == self.frame
                                && self.shared_slice_source_local(source).is_some()
                                && let Some(bits) = Self::scalar_const(&width.shape)
                            {
                                u64::try_from(bits).ok().map(|width| (source, width))
                            } else {
                                None
                            }
                        })
                } else {
                    None
                };
                if matches!(op, mir::BinOp::Sub)
                    && let MirShape::AlignConst(wrapper) = left.shape
                    && Self::scalar_const(&right.shape) == Some(1)
                {
                    return Ok(MirValue {
                        text: "()".into(),
                        ty: dest_ty,
                        shape: MirShape::AlignMask(wrapper),
                    });
                }
                if matches!(op, mir::BinOp::BitAnd) {
                    for (address, mask) in [(&left, &right), (&right, &left)] {
                        if let MirShape::SliceAddress { element, .. } = address.shape
                            && let MirShape::AlignMask(wrapper) = mask.shape
                            && let Some(layout) = super::transparent::transparent_array(self.tcx(), wrapper)
                            && layout.element == element
                        {
                            return self.scalar_const_value(dest_ty, 0);
                        }
                    }
                }
                if Self::shape_has_address(&left.shape) || Self::shape_has_address(&right.shape) {
                    // The only representable address arithmetic is the alignment
                    // and null proof below; symbolic layout constants cannot
                    // become integers.
                    if matches!(left.shape, MirShape::AlignConst(_) | MirShape::AlignMask(_))
                        || matches!(right.shape, MirShape::AlignConst(_) | MirShape::AlignMask(_))
                    {
                        return Err("mir observable layout constant".into());
                    }
                }
                let left_address = Self::address_alignment(&left.shape);
                let right_address = Self::address_alignment(&right.shape);
                if left_address.is_some() || right_address.is_some() {
                    let alignment_proof = match (&left_address, &right_address) {
                        (Some(align), None) => {
                            Self::scalar_const(&right.shape) == Some(u128::from(align.saturating_sub(1)))
                        }
                        (None, Some(align)) => {
                            Self::scalar_const(&left.shape) == Some(u128::from(align.saturating_sub(1)))
                        }
                        _ => false,
                    };
                    if matches!(op, mir::BinOp::BitAnd) && alignment_proof {
                        // Boxes and shared slices are aligned to their payload layout. Fold only
                        // that proof; the token itself never becomes an integer value.
                        return self.scalar_const_value(dest_ty, 0);
                    }
                    let null_proof = match (&left_address, &right_address) {
                        (Some(_), None) => Self::scalar_const(&right.shape) == Some(0),
                        (None, Some(_)) => Self::scalar_const(&left.shape) == Some(0),
                        _ => false,
                    };
                    if matches!(op, mir::BinOp::Eq | mir::BinOp::Ne) && null_proof {
                        // Boxes and shared slices are never null. Equality against zero is
                        // therefore false and inequality true; any other comparison
                        // would expose provenance or identity.
                        let bits = u128::from(matches!(op, mir::BinOp::Ne));
                        return self.scalar_const_value(dest_ty, bits);
                    }
                    return Err("mir observable address".into());
                }
                if let (Some(left_bits), Some(right_bits)) = (
                    Self::scalar_const(&left.shape),
                    Self::scalar_const(&right.shape),
                ) && left.ty == right.ty
                    && matches!(left.ty.kind(), ty::Uint(_))
                    && let Some(width) = self.lower.scalar_width(left.ty)
                    && width < 128
                {
                    let mask = (1u128 << width) - 1;
                    let folded = match op {
                        mir::BinOp::Add => Some(left_bits.wrapping_add(right_bits) & mask),
                        mir::BinOp::Sub => Some(left_bits.wrapping_sub(right_bits) & mask),
                        mir::BinOp::Mul => Some(left_bits.wrapping_mul(right_bits) & mask),
                        mir::BinOp::BitAnd => Some(left_bits & right_bits),
                        mir::BinOp::BitOr => Some(left_bits | right_bits),
                        mir::BinOp::BitXor => Some(left_bits ^ right_bits),
                        _ => None,
                    };
                    if let Some(bits) = folded {
                        return self.scalar_const_value(left.ty, bits);
                    }
                }
                let integer_ranges = left.ty == right.ty
                    && matches!(left.ty.kind(), ty::Uint(_))
                    && self.lower.scalar_width(left.ty).is_some_and(|width| width < 128)
                    && matches!(
                        (
                            Self::scalar_range(&left.shape),
                            Self::scalar_range(&right.shape),
                        ),
                        (Some(_), Some(_))
                    );
                if integer_ranges {
                    let (left_range, right_range) = (
                        Self::scalar_range(&left.shape).unwrap(),
                        Self::scalar_range(&right.shape).unwrap(),
                    );
                    let comparison = match op {
                        mir::BinOp::Lt if left_range.1 < right_range.0 => Some(true),
                        mir::BinOp::Lt if left_range.0 >= right_range.1 => Some(false),
                        mir::BinOp::Le if left_range.1 <= right_range.0 => Some(true),
                        mir::BinOp::Le if left_range.0 > right_range.1 => Some(false),
                        mir::BinOp::Gt if left_range.0 > right_range.1 => Some(true),
                        mir::BinOp::Gt if left_range.1 <= right_range.0 => Some(false),
                        mir::BinOp::Ge if left_range.0 >= right_range.1 => Some(true),
                        mir::BinOp::Ge if left_range.1 < right_range.0 => Some(false),
                        mir::BinOp::Eq if left_range.1 < right_range.0 || right_range.1 < left_range.0 => Some(false),
                        mir::BinOp::Ne if left_range.1 < right_range.0 || right_range.1 < left_range.0 => Some(true),
                        _ => None,
                    };
                    if let Some(bits) = comparison {
                        return self.scalar_const_value(dest_ty, u128::from(bits));
                    }
                }
                let bitand_range = if integer_ranges && matches!(op, mir::BinOp::BitAnd) {
                    let (left_range, right_range) = (
                        Self::scalar_range(&left.shape).unwrap(),
                        Self::scalar_range(&right.shape).unwrap(),
                    );
                    // For nonnegative bitvectors, clearing bits can never
                    // increase a value. In particular x & C is bounded by C
                    // even when x itself is unknown.
                    Some((0, left_range.1.min(right_range.1)))
                } else if matches!(op, mir::BinOp::BitAnd) && matches!(left.ty.kind(), ty::Uint(_)) {
                    let const_bound = Self::scalar_const(&left.shape)
                        .or_else(|| Self::scalar_const(&right.shape));
                    const_bound.map(|bound| (0, bound))
                } else {
                    None
                };
                if matches!(
                    op,
                    mir::BinOp::AddWithOverflow
                        | mir::BinOp::SubWithOverflow
                        | mir::BinOp::MulWithOverflow
                ) {
                    if !matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_)) {
                        return Err("mir checked arithmetic type".into());
                    }
                    let method = match op {
                        mir::BinOp::AddWithOverflow => "add",
                        mir::BinOp::SubWithOverflow => "sub",
                        _ => "mul",
                    };
                    let wrapped = format!("{}.wrapping_{method}({})", left.text, right.text);
                    let overflow = format!(
                        "(try {}.checked_{method}({})).is_err()",
                        left.text, right.text
                    );
                    let first_ty = match left.ty.kind() {
                        ty::Uint(_) | ty::Int(_) => left.ty,
                        _ => return Err("mir checked arithmetic type".into()),
                    };
                    let first = self.value(wrapped.clone(), first_ty);
                    let second = self.value(overflow.clone(), self.tcx().types.bool);
                    return Ok(MirValue {
                        text: format!("({wrapped}, {overflow})"),
                        ty: dest_ty,
                        shape: MirShape::Tuple(vec![first, second]),
                    });
                }
                if wide_int(left.ty) || wide_int(right.ty) {
                    if left.ty != right.ty {
                        return Err("mir mixed 128-bit operator".into());
                    }
                    let text = match op {
                        mir::BinOp::Eq => format!("({} == {})", left.text, right.text),
                        mir::BinOp::Ne => format!("({} != {})", left.text, right.text),
                        mir::BinOp::Lt => Lower::wide_compare_parts(&left.text, &right.text, "<", left.ty.is_signed()),
                        mir::BinOp::Le => Lower::wide_compare_parts(&left.text, &right.text, "<=", left.ty.is_signed()),
                        mir::BinOp::Gt => Lower::wide_compare_parts(&left.text, &right.text, ">", left.ty.is_signed()),
                        mir::BinOp::Ge => Lower::wide_compare_parts(&left.text, &right.text, ">=", left.ty.is_signed()),
                        mir::BinOp::BitAnd => format!("(({}).0 & ({}).0, ({}).1 & ({}).1)", left.text, right.text, left.text, right.text),
                        mir::BinOp::BitOr => format!("(({}).0 | ({}).0, ({}).1 | ({}).1)", left.text, right.text, left.text, right.text),
                        mir::BinOp::BitXor => format!("(({}).0 ^ ({}).0, ({}).1 ^ ({}).1)", left.text, right.text, left.text, right.text),
                        _ => return Err("mir 128-bit operator".into()),
                    };
                    return Ok(self.value(text, dest_ty));
                }
                // rustc lowers derived Ord comparisons to the three-way Cmp
                // operator. For scalar operands it is exactly the ordering of
                // the two values — the enum Ordering ordering is defined by
                // the primitive order, no user code runs.
                if matches!(op, mir::BinOp::Cmp) {
                    let scalar = |ty: Ty<'tcx>| {
                        matches!(
                            ty.kind(),
                            ty::Uint(_) | ty::Int(_) | ty::Bool | ty::Char
                        )
                    };
                    if !scalar(left.ty) || left.ty != right.ty {
                        return Err("mir cmp operator type".into());
                    }
                    // The operands are bound once in the enclosing block:
                    // the comparison mentions each twice, and duplicating
                    // the text would duplicate whatever evaluation produced
                    // it. NaN and floats never reach here — the gate above
                    // accepts only exact scalar types.
                    let ordering = self.lower.ty(dest_ty)?;
                    let left_name = self.lower.unique_local("baMirCmpL".into());
                    let right_name = self.lower.unique_local("baMirCmpR".into());
                    return Ok(self.value(
                        format!(
                            "{{ let {left_name} = {}; let {right_name} = {}; if {left_name} < {right_name} {{ {ordering}.Less }} else {{ (if {left_name} == {right_name} {{ {ordering}.Equal }} else {{ {ordering}.Greater }}) }} }}",
                            left.text, right.text
                        ),
                        dest_ty,
                    ));
                }
                // Operands are pure values, so short-circuiting is exact.
                let logical = left.ty.is_bool();
                let operator = match op {
                    mir::BinOp::BitAnd if logical => "&&",
                    mir::BinOp::BitOr if logical => "||",
                    mir::BinOp::BitXor if logical => "!=",
                    mir::BinOp::Add => "+",
                    mir::BinOp::Sub => "-",
                    mir::BinOp::Mul => "*",
                    mir::BinOp::Div => "/",
                    mir::BinOp::Rem => "%",
                    mir::BinOp::BitAnd => "&",
                    mir::BinOp::BitOr => "|",
                    mir::BinOp::BitXor => "^",
                    mir::BinOp::Shl | mir::BinOp::ShlUnchecked => "<<",
                    mir::BinOp::Shr | mir::BinOp::ShrUnchecked => ">>",
                    mir::BinOp::Eq => "==",
                    mir::BinOp::Ne => "!=",
                    mir::BinOp::Lt => "<",
                    mir::BinOp::Le => "<=",
                    mir::BinOp::Gt => ">",
                    mir::BinOp::Ge => ">=",
                    _ => return Err(format!("mir binary operator {op:?}")),
                };
                if matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_))
                    && matches!(op, mir::BinOp::Add | mir::BinOp::Sub | mir::BinOp::Mul)
                {
                    let method = match op {
                        mir::BinOp::Add => "add",
                        mir::BinOp::Sub => "sub",
                        _ => "mul",
                    };
                    return Ok(self.value(
                        format!("{}.wrapping_{method}({})", left.text, right.text),
                        dest_ty,
                    ));
                }
                if matches!(left.ty.kind(), ty::Uint(_) | ty::Int(_))
                    && matches!(
                        op,
                        mir::BinOp::Shl | mir::BinOp::Shr | mir::BinOp::Div | mir::BinOp::Rem
                    )
                {
                    // MIN / -1 and MIN % -1 can panic even with a nonzero divisor.
                    let safe_divisor = if matches!(op, mir::BinOp::Div | mir::BinOp::Rem) {
                        if let mir::Operand::Constant(constant) = right_operand {
                            let konst: mir::Const<'tcx> = self.instantiate(constant.const_);
                            let env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                            self.lower
                                .scalar_width(right.ty)
                                .and_then(|width| {
                                    konst
                                        .eval(self.tcx(), env, constant.span)
                                        .ok()?
                                        .try_to_bits(Size::from_bits(width))
                                        .filter(|bits| {
                                            !matches!(right.ty.kind(), ty::Int(_))
                                                || *bits != u128::MAX >> (128 - width)
                                        })
                                })
                                .is_some_and(|bits| bits != 0)
                        } else {
                            false
                        }
                    } else {
                        false
                    };
                    if !safe_divisor && !self.machine {
                        return Err("mir effectful integer operator".into());
                    }
                }
                let rhs = if matches!(
                    op,
                    mir::BinOp::Shl
                        | mir::BinOp::Shr
                        | mir::BinOp::ShlUnchecked
                        | mir::BinOp::ShrUnchecked
                ) {
                    // MIR checks overflow separately with Assert, on the
                    // original count. The shift itself uses the low bits.
                    // Mask before converting to Blood's required LHS type,
                    // including for signed or wider counts.
                    let width = self.lower.scalar_width(left.ty).ok_or("mir shift width")?;
                    let mask = width - 1;
                    if matches!(right_operand, mir::Operand::Constant(_))
                        && let Some(bits) = Self::scalar_const(&right.shape)
                    {
                        self.scalar_const_value(left.ty, bits & u128::from(mask))?.text
                    } else {
                        let count = format!("({} & {mask})", right.text);
                        let target = self.lower.ty(left.ty)?;
                        if target == self.lower.ty(right.ty)? {
                            count
                        } else {
                            format!("{count}.to_{target}()")
                        }
                    }
                } else {
                    right.text
                };
                let mut result = self.value(format!("({} {operator} {rhs})", left.text), dest_ty);
                if let Some((min, max)) = bitand_range {
                    result.shape = MirShape::ScalarRange { min, max };
                } else if let Some((source, width)) = slice_len_eq {
                    result.shape = MirShape::SliceLenEq {
                        source,
                        width,
                        frame: self.frame,
                    };
                }
                Ok(result)
            }
            mir::Rvalue::UnaryOp(mir::UnOp::PtrMetadata, operand) => {
                // Slice/str metadata is exactly the length in Blood. For a
                // proven subrange it is the range width, not the backing length.
                let length_source = operand
                    .place()
                    .and_then(|place| place.as_local())
                    .and_then(|local| self.shared_slice_source_local(local));
                let operand = self.eval_operand(operand, env)?;
                if let MirShape::MutSliceAddress { start, end, .. } = &operand.shape {
                    return Ok(MirValue {
                        text: format!("({end} - {start})"),
                        ty: self.tcx().types.usize,
                        shape: MirShape::Plain,
                    });
                }
                if Self::shape_has_address(&operand.shape) {
                    return Err("mir observable address metadata".into());
                }
                return Ok(MirValue {
                    text: format!("{}.len()", operand.text),
                    ty: self.tcx().types.usize,
                    shape: length_source
                        .map(|source| MirShape::SliceLen {
                            source,
                            frame: self.frame,
                        })
                        .unwrap_or(MirShape::Plain),
                });
            }
            mir::Rvalue::UnaryOp(op, operand) => {
                let operand = self.eval_operand(operand, env)?;
                if Self::shape_has_address(&operand.shape) {
                    return Err("mir observable address".into());
                }
                if wide_int(operand.ty) {
                    return Err("mir 128-bit operator".into());
                }
                let operator = match op {
                    mir::UnOp::Not if operand.ty.is_integral() => "~",
                    mir::UnOp::Not => "!",
                    mir::UnOp::Neg => "-",
                    _ => return Err("mir unary operator".into()),
                };
                if matches!(op, mir::UnOp::Neg)
                    && matches!(operand.ty.kind(), ty::Uint(_) | ty::Int(_))
                {
                    return Err("mir integer negation".into());
                }
                Ok(self.value(format!("({operator}{})", operand.text), dest_ty))
            }
            mir::Rvalue::Cast(mir::CastKind::BoxDerefTransmute, operand, target) => {
                let bx = self.eval_operand(operand, env)?;
                let target = self.instantiate(*target);
                if let MirShape::BoxAddress { target: pointee, box_text, align, dereferenceable } = bx.shape.clone() {
                    if !matches!(*target.kind(),
                        ty::RawPtr(raw_pointee, hir::Mutability::Not) if raw_pointee == pointee)
                    {
                        return Err("mir box pointer type".into());
                    }
                    return Ok(MirValue {
                        text: bx.text,
                        ty: target,
                        shape: MirShape::BoxAddress { target: pointee, box_text, align, dereferenceable },
                    });
                }
                let MirShape::BoxStorage(inner) = bx.shape else {
                    return Err("mir box pointer projection".into());
                };
                if !matches!(*target.kind(),
                    ty::RawPtr(pointee, hir::Mutability::Not) if pointee == inner)
                {
                    return Err("mir box pointer type".into());
                }
                Ok(MirValue {
                    text: bx.text,
                    ty: inner,
                    shape: MirShape::BoxDeref,
                })
            }
            mir::Rvalue::Cast(kind, operand, target) => {
                let operand = self.eval_operand(operand, env)?;
                let target = self.instantiate(*target);
                if Self::shape_has_address(&operand.shape)
                    && !matches!(kind, mir::CastKind::PtrToPtr | mir::CastKind::Transmute)
                {
                    return Err("mir observable address cast".into());
                }
                match kind {
                    mir::CastKind::IntToInt => {
                        if operand.ty == target {
                            return Ok(self.value(operand.text, target));
                        }
                        if wide_int(operand.ty) || wide_int(target) {
                            if operand.ty == target {
                                return Ok(self.value(operand.text, target));
                            }
                            let text = if wide_int(operand.ty) && wide_int(target) {
                                operand.text
                            } else if wide_int(operand.ty) {
                                let low = format!("({}).0", operand.text);
                                match target.kind() {
                                    ty::Uint(ty::UintTy::U64) | ty::Uint(ty::UintTy::Usize) => low,
                                    ty::Int(ty::IntTy::I64) | ty::Int(ty::IntTy::Isize) => format!("{low}.to_i64()"),
                                    _ => {
                                        let suffix = self.lower.ty(target)?;
                                        format!("{low}.to_{suffix}()")
                                    }
                                }
                            } else {
                                let low = match operand.ty.kind() {
                                    ty::Uint(ty::UintTy::U64) | ty::Uint(ty::UintTy::Usize) => operand.text.clone(),
                                    ty::Int(ty::IntTy::I64) | ty::Int(ty::IntTy::Isize) => format!("({}).to_u64()", operand.text),
                                    ty::Bool => format!("(if {} {{ 1u64 }} else {{ 0u64 }})", operand.text),
                                    _ if operand.ty.is_integral() => format!("({}).to_u64()", operand.text),
                                    _ => return Err("mir 128-bit cast".into()),
                                };
                                let high = if operand.ty.is_signed() {
                                    format!("if {} < 0 {{ {}u64 }} else {{ 0u64 }}", operand.text, u64::MAX)
                                } else {
                                    "0u64".into()
                                };
                                format!("({low}, {high})")
                            };
                            return Ok(self.value(text, target));
                        }
                        let suffix = self.lower.ty(target)?;
                        if operand.ty.is_bool() {
                            return Ok(self.value(
                                format!(
                                    "(if {} {{ 1{suffix} }} else {{ 0{suffix} }})",
                                    operand.text
                                ),
                                target,
                            ));
                        }
                        if self.lower.ty(operand.ty).ok().as_deref() == Some(suffix.as_str()) {
                            return Ok(self.value(operand.text, target));
                        }
                        Ok(self.value(format!("({}).to_{suffix}()", operand.text), target))
                    }
                    // Lower integer-to-float casts at the MIR destination
                    // precision, including rounding for 32-bit inputs to f32.
                    mir::CastKind::IntToFloat
                        if matches!(target.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64))
                            && operand.ty.is_integral()
                            && self
                                .lower
                                .scalar_width(operand.ty)
                                .is_some_and(|bits| bits <= 32) =>
                    {
                        let suffix = self.lower.ty(target)?;
                        Ok(self.value(format!("({}).to_{suffix}()", operand.text), target))
                    }
                    mir::CastKind::PointerCoercion(
                        ty::adjustment::PointerCoercion::Unsize,
                        _,
                    ) => {
                        let ty::Ref(_, target_inner, hir::Mutability::Not) = target.kind() else {
                            return Err("mir mutable unsize".into());
                        };
                        let ty::Ref(_, source_inner, hir::Mutability::Not) = operand.ty.kind() else {
                            return Err("mir unsize source".into());
                        };
                        match target_inner.kind() {
                            ty::Slice(target_element) => match source_inner.kind() {
                                // Shared array-to-slice unsizing is a whole-array
                                // view. Both sides erase the shared reference in
                                // Blood. Slice-to-slice unsizing is the identity.
                                ty::Array(source_element, _) if source_element == target_element => {
                                    Ok(self.value(format!("(({})[..])", operand.text), target))
                                }
                                ty::Slice(source_element) if source_element == target_element => {
                                    Ok(self.value(operand.text, target))
                                }
                                _ => Err("mir unsupported unsize".into()),
                            },
                            ty::Dynamic(..) if !source_inner.has_non_region_param() => {
                                let mut value = self.value(operand.text, target);
                                value.shape = MirShape::DynConcrete {
                                    object: *target_inner,
                                    implementor: *source_inner,
                                };
                                Ok(value)
                            }
                            _ => Err("mir unsize target".into()),
                        }
                    }
                    mir::CastKind::PtrToPtr
                        if let MirShape::MutSliceAddress { .. } = operand.shape
                            && matches!(target.kind(), ty::RawPtr(_, hir::Mutability::Mut) | ty::RawPtr(_, hir::Mutability::Not)) =>
                    {
                        Ok(MirValue { ty: target, ..operand })
                    }
                    mir::CastKind::Transmute
                        if let MirShape::MutSliceAddress { align: Some(align), .. } = operand.shape
                            && target == self.tcx().types.usize =>
                    {
                        // The address itself is unrepresentable. Keep only a
                        // non-zero aligned token; binary-address reasoning
                        // folds the alignment/null proofs and rejects any
                        // observable use of the numeric address.
                        Ok(MirValue {
                            text: format!("{align}u64"),
                            ty: target,
                            ..operand
                        })
                    }
                    mir::CastKind::PtrToPtr
                        if let MirShape::SliceAddress { .. } = operand.shape
                            && matches!(operand.ty.kind(), ty::RawPtr(_, hir::Mutability::Not))
                            && matches!(target.kind(), ty::RawPtr(_, hir::Mutability::Not)) =>
                    {
                        // The shape is provenance for the original shared
                        // element storage, not a proof that the current raw
                        // pointee type is that element. Dereference re-checks
                        // the final wrapper layout before copying it.
                        Ok(MirValue { ty: target, ..operand })
                    }
                    mir::CastKind::Transmute
                        if matches!(operand.shape, MirShape::SliceAddress { .. })
                            && target == self.tcx().types.usize =>
                    {
                        Ok(MirValue { ty: target, ..operand })
                    }
                    mir::CastKind::PtrToPtr
                        if let MirShape::BoxAddress { target: pointee, dereferenceable, .. } = operand.shape.clone() =>
                    {
                        let ty::RawPtr(raw_pointee, hir::Mutability::Not) = *target.kind() else {
                            return Err("mir box pointer cast".into());
                        };
                        if raw_pointee != pointee && !raw_pointee.is_unit() {
                            return Err("mir box pointer reinterpretation".into());
                        }
                        let shape = match operand.shape.clone() {
                            MirShape::BoxAddress { target, box_text, align, .. } => {
                                MirShape::BoxAddress {
                                    target,
                                    box_text,
                                    align,
                                    dereferenceable: dereferenceable && raw_pointee == pointee,
                                }
                            }
                            _ => unreachable!(),
                        };
                        Ok(MirValue {
                            text: operand.text,
                            ty: target,
                            shape,
                        })
                    }
                    mir::CastKind::Transmute
                        if crate::types::shared_str(operand.ty)
                            && crate::types::shared_slice(target)
                            && matches!(target.peel_refs().kind(), ty::Slice(element) if *element == self.tcx().types.u8) =>
                    {
                        let bytes = self.lower.unique_local("baMirBytes".into());
                        Ok(self.value(
                            format!("{{ let {bytes}: [u8] = {}; {bytes} }}", operand.text),
                            target,
                        ))
                    }
                    mir::CastKind::Transmute
                        if matches!(operand.shape, MirShape::BoxAddress { .. })
                            && target == self.tcx().types.usize =>
                    {
                        // The alignment proof needs the compiler-generated usize
                        // transmute. It is not dereferenceable or observable: every
                        // arithmetic/comparison use is folded only when it proves
                        // the Box invariant, and all other uses are rejected.
                        let shape = match operand.shape.clone() {
                            MirShape::BoxAddress { target, box_text, align, .. } => {
                                MirShape::BoxAddress {
                                    target,
                                    box_text,
                                    align,
                                    dereferenceable: false,
                                }
                            }
                            _ => unreachable!(),
                        };
                        Ok(MirValue {
                            text: operand.text,
                            ty: target,
                            shape,
                        })
                    }
                    mir::CastKind::PtrToPtr | mir::CastKind::Transmute
                        if crate::types::nonzero_primitive(self.tcx(), operand.ty)
                            == Some(target) =>
                    {
                        // NonZero<T> is erased to T in Blood, so its repr-transparent
                        // scalar transmute is the identity in this representation.
                        Ok(self.value(operand.text, target))
                    }
                    mir::CastKind::PtrToPtr | mir::CastKind::Transmute => Err(format!(
                        "mir pointer cast {} from {} to {} kind {:?}",
                        operand.text, operand.ty, target, kind
                    )),
                    _ => Err("mir cast".into()),
                }
            }
            mir::Rvalue::Aggregate(kind, operands) => {
                let partial_inclusion = match (&**kind, dest_ty.kind()) {
                    (mir::AggregateKind::Adt(_, variant, ..), ty::Adt(def, _))
                        if def.is_struct() =>
                    {
                        let inclusion = self.partial_view_field_inclusion(dest_ty, *variant);
                        if inclusion.as_ref().is_some_and(|fields| fields.len() != operands.len()) {
                            return Err("mir partial view aggregate arity".into());
                        }
                        inclusion
                    }
                    _ => None,
                };
                let mut values = Vec::new();
                for (operand_index, operand) in operands.iter().enumerate() {
                    if partial_inclusion
                        .as_ref()
                        .is_some_and(|fields| !fields[operand_index])
                    {
                        // For drop-bearing owners, even a fieldwise move
                        // requires evidence about the source's omitted state.
                        if !self.partial_update_operand(operand, dest_ty, operand_index, env)
                            && !self.representation_empty_mir_operand(operand, &env)
                        {
                            return Err("mir construction of omitted partial field".into());
                        }
                        continue;
                    }
                    values.push(self.eval_operand(operand, env)?);
                }
                if values
                    .iter()
                    .any(|value| Self::shape_has_address(&value.shape))
                {
                    return Err("mir observable address aggregate".into());
                }
                let virtual_aggregate = self.machine
                    && values.iter().any(|value| {
                        Self::shape_bears_closure(&value.shape)
                            || (value.text.is_empty()
                                && matches!(
                                    value.shape,
                                    MirShape::Adt { .. } | MirShape::Tuple(_)
                                ))
                    });
                if virtual_aggregate {
                    let shape = match &**kind {
                        mir::AggregateKind::Adt(_, variant, ..) => MirShape::Adt {
                            variant: *variant,
                            fields: values,
                        },
                        _ => MirShape::Tuple(values),
                    };
                    return Ok(MirValue {
                        text: String::new(),
                        ty: dest_ty,
                        shape,
                    });
                }
                match &**kind {
                    mir::AggregateKind::Tuple => {
                        let mut parts = Vec::new();
                        for value in &values {
                            // Shared byte slices become owned snapshots inside tuples.
                            if self.machine && self.borrowed_bytes(value.ty) {
                                parts.push(format!("({}).to_vec()", value.text));
                            } else {
                                parts.push(self.machine_duplicated_text(value)?);
                            }
                        }
                        let text = mir_tuple_text(&parts);
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Tuple(values),
                        })
                    }
                    mir::AggregateKind::Array(..) => {
                        let mut parts = Vec::new();
                        for value in &values {
                            parts.push(self.machine_duplicated_text(&value)?);
                        }
                        let text = format!("[{}]", parts.join(", "));
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Tuple(values),
                        })
                    }
                    mir::AggregateKind::Adt(_, variant, adt_args, _, _) => {
                        let ty::Adt(def, _) = dest_ty.kind() else {
                            return Err("mir adt aggregate type".into());
                        };
                        if def.is_phantom_data() {
                            return Ok(MirValue {
                                text: "()".into(),
                                ty: dest_ty,
                                shape: MirShape::Plain,
                            });
                        }
                        if self.control_flow_option_output(dest_ty).is_some() {
                            let variant_def = def.variant(*variant);
                            let type_name = self.machine_local_type(dest_ty)?;
                            let text = if self.tcx().is_lang_item(
                                variant_def.def_id,
                                LangItem::ControlFlowContinue,
                            ) {
                                if values.len() != 1 {
                                    return Err("mir control-flow continue aggregate".into());
                                }
                                format!("{type_name}.Some({})", self.machine_duplicated_text(&values[0])?)
                            } else if self.tcx().is_lang_item(
                                variant_def.def_id,
                                LangItem::ControlFlowBreak,
                            ) {
                                format!("{type_name}.None")
                            } else {
                                return Err("mir control-flow aggregate variant".into());
                            };
                            return Ok(MirValue {
                                text,
                                ty: dest_ty,
                                shape: MirShape::ControlFlowOption,
                            });
                        }
                        let variant_def = def.variant(*variant);
                        let raw_type_name = if partial_inclusion.is_some() {
                            self.lower.mir_machine_type(dest_ty)?
                        } else if self.tcx().is_lang_item(def.did(), LangItem::Option)
                            && self.tcx().is_lang_item(variant_def.def_id, LangItem::OptionNone)
                            && values.is_empty()
                        {
                            // None carries no payload or drop glue. When the
                            // payload is outside the representable subset, a
                            // tag-only option is exact for this constructor;
                            // any later Some construction or payload use is
                            // still rejected on its own path.
                            self.lower
                                .ty(dest_ty)
                                .unwrap_or_else(|_| "Option<()>".into())
                        } else {
                            self.lower.ty(dest_ty)?
                        };
                        let tuple_struct = def.is_struct()
                            && values.len() > 1
                            && raw_type_name.starts_with('(')
                            && raw_type_name.ends_with(')');
                        if tuple_struct && partial_inclusion.is_some() {
                            return Err("mir tuple partial view aggregate".into());
                        }
                        let type_name = Self::constructor_path(&raw_type_name);
                        let text = if self.tcx().is_lang_item(def.did(), LangItem::Option) {
                            if variant_def.name.as_str() == "None" {
                                format!("{type_name}.None")
                            } else {
                                format!("{type_name}.Some({})", self.machine_duplicated_text(&values[0])?)
                            }
                        } else if crate::types::result_parts(self.tcx(), dest_ty).is_some() {
                            let variant_name = ident(variant_def.name);
                            if values.len() != 1 {
                                return Err("mir Result aggregate".into());
                            }
                            format!("{type_name}.{variant_name}({})", self.machine_duplicated_text(&values[0])?)
                        } else if self.lower.program.types.integer_range(dest_ty) {
                            if values.len() != 2 {
                                return Err("mir range aggregate fields".into());
                            }
                            format!(
                                "({}, {})",
                                self.machine_duplicated_text(&values[0])?,
                                self.machine_duplicated_text(&values[1])?
                            )
                        } else if def.is_struct() {
                            // An aggregate holding a closure field can never
                            // materialize: closures have no Blood text. The
                            // value stays virtual — fieldwise in the shape
                            // with empty text — and only dissolution consumers
                            // (adapter next fusion) may read it. Any other use
                            // fails at the materialization point, soundly.
                            let virtual_closure = self.machine
                                && values.iter().any(|value| matches!(value.shape, MirShape::Closure(..)));
                            if virtual_closure {
                                String::new()
                            } else if tuple_struct {
                                let mut fields = Vec::new();
                                for value in &values {
                                    fields.push(self.machine_duplicated_text(value)?);
                                }
                                format!("({})", fields.join(", "))
                            } else {
                                let map_fnptr = match dest_ty.kind() {
                                    ty::Adt(_, map_args)
                                        if crate::types::std_iter_adaptor(self.tcx(), dest_ty) == Some("map")
                                            && matches!(map_args.type_at(1).kind(), ty::FnPtr(..)) =>
                                    {
                                        Some(map_args.type_at(1))
                                    }
                                    _ => None,
                                };
                                let map_wrapper = map_fnptr
                                    .and_then(|fp| self.lower.program.types.map_fnptr_wrapper(fp));
                                let vec_iter_inner = match dest_ty.kind() {
                                    ty::Adt(_, map_args)
                                        if crate::types::std_iter_adaptor(self.tcx(), dest_ty) == Some("map") =>
                                    {
                                        self.lower.program.types.vec_into_iter(map_args.type_at(0))
                                    }
                                    _ => false,
                                };
                                let mut fields = Vec::new();
                                for (field, value) in variant_def
                                    .fields
                                    .iter()
                                    .enumerate()
                                    .filter(|(index, _)| {
                                        partial_inclusion.as_ref().is_none_or(|included| included[*index])
                                    })
                                    .map(|(_, field)| field)
                                    .zip(&values)
                                {
                                    let text = self.machine_duplicated_text(value)?;
                                    // The map closure field is typed as the
                                    // wrapper struct in every signature, so the
                                    // construction wraps the fn pointer value in
                                    // the same nominal struct.
                                    // rustc types the aggregate fields: the
                                    // closure value must itself be the exact fn
                                    // pointer of the map instantiation, and the
                                    // iter operand the genuine vec::IntoIter —
                                    // anything else is an honest failure rather
                                    // than a silent reinterpretation.
                                    let operand_fnptr = matches!(value.ty.kind(), ty::FnPtr(..));
                                    // A stored fn value can only ever be
                                    // called through witness rows, and those
                                    // typecheck only for Copy data: extracted
                                    // fn values on affine input or output are
                                    // always refused by the blood checker
                                    // (view_escapes). Refuse the construction
                                    // honestly instead of emitting blood that
                                    // can never verify.
                                    if operand_fnptr
                                        && let ty::FnPtr(sig_tys, _) = value.ty.kind()
                                    {
                                        let sig = sig_tys.skip_binder();
                                        let env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                                        let affine = |ty: Ty<'tcx>| {
                                            !ty.is_ref()
                                                && !ty.has_escaping_bound_vars()
                                                && !ty.has_non_region_param()
                                                && !self.tcx().type_is_copy_modulo_regions(env, ty)
                                        };
                                        if sig.inputs().iter().any(|ty| affine(*ty)) || affine(sig.output()) {
                                            return Err("stored fn value with affine signature".into());
                                        }
                                    }
                                    let operand_vec_into_iter =
                                        self.lower.program.types.vec_into_iter(value.ty);
                                    let text = if field.name.as_str() == "f"
                                        && let Some(wrapper) = &map_wrapper
                                    {
                                        if !operand_fnptr {
                                            return Err("map closure field is not the fn pointer".into());
                                        }
                                        format!("{wrapper} {{ f: {text} }}")
                                    } else if field.name.as_str() == "iter" && vec_iter_inner {
                                        if !operand_vec_into_iter {
                                            return Err("map iter field is not vec::IntoIter".into());
                                        }
                                        // The erased representation of a vec
                                        // IntoIter value crossing a construction
                                        // is the owned vector of exactly its
                                        // remaining elements, so the nominal
                                        // cursor starts at position zero with
                                        // the whole vector as its data. A
                                        // machine-cursor shape can never reach
                                        // this point: it is not representable as
                                        // the erased vector and fails earlier.
                                        let element = match dest_ty.kind() {
                                            ty::Adt(_, map_args) => match map_args.type_at(0).kind() {
                                                ty::Adt(_, inner_args) => self.lower.ty(inner_args.type_at(0)).ok(),
                                                _ => None,
                                            },
                                            _ => None,
                                        };
                                        if let Some(element) = element {
                                            format!("BaVecIter<{element}> {{ data: {text}, pos: 0u64 }}")
                                        } else {
                                            return Err("map vec cursor element".into());
                                        }
                                    } else {
                                        text
                                    };
                                    fields.push(format!("{}: {}", ident(field.name), text));
                                }
                                format!("{type_name} {{ {} }}", fields.join(", "))
                            }
                        } else {
                            let variant_name = ident(variant_def.name);
                            if values.is_empty() {
                                format!("{type_name}.{variant_name}")
                            } else {
                                let mut fields = Vec::new();
                                for (field, value) in variant_def
                                    .fields
                                    .iter()
                                    .enumerate()
                                    .filter(|(index, _)| {
                                        partial_inclusion.as_ref().is_none_or(|included| included[*index])
                                    })
                                    .map(|(_, field)| field)
                                    .zip(&values)
                                {
                                    let text = self.machine_duplicated_text(value)?;
                                    fields.push(format!("{}: {}", ident(field.name), text));
                                }
                                format!("{type_name}.{variant_name} {{ {} }}", fields.join(", "))
                            }
                        };
                        let _ = self.instantiate(*adt_args);
                        Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: if tuple_struct {
                                MirShape::Tuple(values)
                            } else if partial_inclusion.is_some()
                                && dest_ty.needs_drop(self.tcx(), ty::TypingEnv::post_analysis(self.tcx(), self.lower.id))
                                && self.lower.empty_partial_is_inert(dest_ty)
                            {
                                MirShape::EmptyPartial
                            } else {
                                MirShape::Adt {
                                    variant: *variant,
                                    fields: values,
                                }
                            },
                        })
                    }
                    mir::AggregateKind::Closure(..) => Err("mir closure aggregate".into()),
                    _ => Err(format!("mir aggregate {kind:?}")),
                }
            }
            _ => Err(format!("mir rvalue {value:?}")),
        }
    }

    fn mir_slice_index(
        &mut self,
        method: DefId,
        inputs: &[MirValue<'tcx>],
        seed: usize,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let trait_impl = self.tcx().lang_items().index_trait() == Some(method)
            || self
                .tcx()
                .impl_of_assoc(method)
                .and_then(|imp| self.tcx().impl_opt_trait_ref(imp))
                .is_some_and(|trait_ref| {
                    self.tcx().lang_items().index_trait() == Some(trait_ref.def_id())
                });
        if !trait_impl {
            return Ok(None);
        }
        self.checked_slice_range(inputs, seed)
    }

    // Only the standard Range<usize> denotes this half-open interval.
    // Check it in Blood before producing a view, even when the Rust caller
    // has taken responsibility for the bounds via get_unchecked.
    fn checked_slice_range(
        &mut self,
        inputs: &[MirValue<'tcx>],
        seed: usize,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        if inputs.len() != 2 {
            return Ok(None);
        }
        let receiver = self.normalize_ty(inputs[0].ty.peel_refs());
        if !matches!(receiver.kind(), ty::Slice(_) | ty::Str) {
            return Ok(None);
        }
        let index_ty = self.normalize_ty(inputs[1].ty.peel_refs());
        let ty::Adt(def, index_args) = index_ty.kind() else {
            return Ok(None);
        };
        if !self.tcx().is_lang_item(def.did(), LangItem::Range) {
            return Ok(None);
        }
        let variant = def.non_enum_variant();
        let is_range = variant.fields.len() == 2
            && variant
                .fields
                .get(rustc_abi::FieldIdx::from_usize(0))
                .is_some_and(|field| field.name.as_str() == "start")
            && variant
                .fields
                .get(rustc_abi::FieldIdx::from_usize(1))
                .is_some_and(|field| field.name.as_str() == "end")
            && variant.fields.iter().all(|field| {
                self.instantiate_ty(field.ty(self.tcx(), index_args).skip_norm_wip()) == self.tcx().types.usize
            });
        if !is_range {
            return Ok(None);
        }
        let slice = format!("baMirSlice{seed}");
        let bounds = format!("baMirRange{seed}");
        let range = format!("{slice}[{bounds}.0..{bounds}.1]");
        let snapshot = match receiver.kind() {
            ty::Str => format!(
                "assert std.text.is_char_boundary({slice}, {bounds}.0) && std.text.is_char_boundary({slice}, {bounds}.1)\n({range}).clone()"
            ),
            _ => range,
        };
        let text = format!(
            "{{ let {slice} = {}
let {bounds} = {}
assert {bounds}.0 <= {bounds}.1 && {bounds}.1 <= {slice}.len()
{snapshot} }}",
            inputs[0].text, inputs[1].text
        );
        Ok(Some(MirValue {
            text,
            ty: inputs[0].ty,
            shape: MirShape::Plain,
        }))
    }

    // Prove a trait requirement in the caller's environment. This uses the
    // same trait solver as rustc, so direct bounds, supertraits and concrete
    // implementations are all accepted without enumerating trait shapes.
    fn mir_trait_bound_proven(&self, owner: DefId, actual: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let generics = self.tcx().generics_of(owner);
        if generics
            .own_params
            .iter()
            .filter(|param| matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            .count()
            != 1
            || generics
                .own_params
                .iter()
                .any(|param| matches!(param.kind, ty::GenericParamDefKind::Const { .. }))
        {
            return false;
        }
        let mut args: Vec<ty::GenericArg<'tcx>> = Vec::new();
        for param in &generics.own_params {
            match param.kind {
                ty::GenericParamDefKind::Type { .. } => args.push(actual.into()),
                ty::GenericParamDefKind::Lifetime => {
                    args.push(self.tcx().lifetimes.re_erased.into())
                }
                ty::GenericParamDefKind::Const { .. } => return false,
            }
        }
        let infcx = self.tcx().infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            self.tcx(),
            ObligationCause::dummy(),
            self.tcx().param_env(self.lower.id),
            ty::TraitRef::new(self.tcx(), owner, args),
        );
        infcx.predicate_must_hold_modulo_regions(&obligation)
    }

    // Render a parametric trait dispatch discovered inside dependency MIR.
    // Only the MIR machine can carry a single mutable caller place
    // through dispatch. Value-level inlining accepts shared inputs.
    // The Item type of a parametric receiver is only usable when rustc's
    // projection of it normalizes in the caller's environment to exactly
    // the type the machine expects inside the Option output of next.
    fn next_item_proven(&self, implementor_ty: Ty<'tcx>, output_ty: Ty<'tcx>) -> bool {
        let tcx = self.tcx();
        let Some(iterator) = tcx.lang_items().iterator_trait() else {
            return false;
        };
        let Some(item_assoc) = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem) else {
            return false;
        };
        let proj = Ty::new_projection(
            tcx,
            ty::IsRigid::No,
            item_assoc,
            tcx.mk_args(&[implementor_ty.into()]),
        );
        let normalized = self.normalize_ty(proj);
        if normalized.has_aliases() {
            return false;
        }
        let ty::Adt(def, args) = output_ty.kind() else {
            return false;
        };
        tcx.is_diagnostic_item(rustc_span::sym::Option, def.did()) && args.type_at(0) == normalized
    }

    fn mir_trait_operation(
        &mut self,
        method: DefId,
        method_args: ty::GenericArgsRef<'tcx>,
        inputs: &[MirValue<'tcx>],
        output_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let Some(owner) = self.tcx().trait_of_assoc(method) else {
            return Ok(None);
        };
        // MIR supplies the method type arguments at the call site. The
        // formatter protocol has a fixed receiver and erases only regions.
        let fmt_protocol = self.fmt_signature(method).is_some();
        let mut type_args = method_args.types();
        let Some(first_type) = type_args.next() else {
            return Ok(None);
        };
        let extra_types = type_args.count();
        if method_args.iter().any(|arg| arg.as_const().is_some())
            || (fmt_protocol && extra_types != 0)
        {
            return Ok(None);
        }
        let implementor_ty = self.normalize_ty(first_type);
        let operation_args = if fmt_protocol {
            method_args
        } else {
            self.tcx().mk_args_from_iter(method_args.iter().enumerate().map(|(index, arg)| {
                if index == 0 { implementor_ty.into() } else { arg }
            }))
        };
        // A Rust predicate alone does not ensure a matching Blood
        // operation, e.g. the built-in Ord bound carries no synthetic impl.
        let hidden_param_bound = matches!(implementor_ty.kind(), ty::Param(param)
            if !self.lower.program.functions[&self.lower.key].traits.contains(&(owner, param.index)));
        // A hidden associated-type trait cannot be written exactly from this
        // use alone: Iterator::size_hint, for example, does not determine the
        // Item parameter of Blood's all-or-nothing Iterator witness. Such a
        // use may still fall back to an exactly resolved default body.
        if hidden_param_bound && !crate::types::associated_types(self.tcx(), owner).is_empty() {
            // Iterator::next determines Item exactly: its output is
            // Option<Item>, so the machine type of the destination pins the
            // witness parameter — but only when rustc's own projection
            // normalizes to that same type in this environment.
            let next_determines_item = self.tcx().is_lang_item(method, LangItem::IteratorNext)
                && self.next_item_proven(implementor_ty, output_ty);
            if !next_determines_item {
                return Ok(None);
            }
        }
        if !self.mir_trait_bound_proven(owner, implementor_ty) {
            return Ok(None);
        }
        // A dependency may invoke a bound the caller's HIR never mentions.
        // Record it only once the corresponding Blood operation is selected.
        let record_bound = |lower: &Lower<'_, 'tcx>| {
            if hidden_param_bound
                || super::calls::projected_receiver_bound(lower.tcx, implementor_ty, owner)
            {
                lower.propagated_refs.borrow_mut().push(ty::TraitRef::new(
                    lower.tcx, owner, [implementor_ty],
                ));
            }
        };
        // A concrete standard container dereferences to its elements by the
        // core container semantics; no user-written witness or allocation is
        // involved. Render that view directly instead of requiring a synthetic
        // implementation for every instantiation of Vec/array/slice.
        if self.tcx().lang_items().deref_trait() == Some(owner)
            && self.tcx().item_name(method).as_str() == "deref"
            && inputs.len() == 1
        {
            let peeled = implementor_ty.peel_refs();
            let direct = if peeled.is_slice() {
                Some(inputs[0].text.clone())
            } else if peeled
                .ty_adt_def()
                .is_some_and(|def| self.tcx().is_lang_item(def.did(), LangItem::String))
            {
                Some(inputs[0].text.clone())
            } else if peeled.ty_adt_def().is_some_and(|def| {
                self.tcx().is_diagnostic_item(rustc_span::sym::Vec, def.did())
            }) || matches!(peeled.kind(), ty::Array(..))
            {
                Some(format!("{}[..]", inputs[0].text))
            } else {
                None
            };
            if let Some(text) = direct {
                return Ok(Some(MirValue {
                    text,
                    ty: output_ty,
                    shape: MirShape::Plain,
                }));
            }
        }
        // A nominal dependency implementor cannot be satisfied by a local or
        // handwritten witness in this crate. Ordinary resolution below may
        // still prove and inline the dependency's unique implementation; if
        // it cannot, emitting a trait operation would only produce a missing
        // impl in the final Blood package.
        let peeled = implementor_ty.peel_refs();
        let parametric = matches!(peeled.kind(), ty::Param(_) | ty::Alias(..));
        if !parametric
            && (extra_types != 0
                || (!owner.is_local() && !peeled.ty_adt_def().is_some_and(|def| def.did().is_local())))
        {
            return Ok(None);
        }
        // A witness row is shared by all callers. A type parameter from
        // one caller would escape its scope in the method declaration.
        let method_types = super::traits::method_type_arguments(self.tcx(), method, operation_args);
        if method_types.iter().any(|(_, ty)| ty.has_non_region_param()) {
            return Ok(None);
        }
        let raw_sig = self
            .tcx()
            .fn_sig(method)
            .instantiate(self.tcx(), operation_args);
        let sig = self
            .tcx()
            .instantiate_bound_regions_with_erased(raw_sig.skip_normalization());
        // Keep the trait's own parameters formal, including Self. Substitute
        // only the type arguments belonging to this method.
        let parents = self.tcx().generics_of(owner).count();
        let identity = ty::GenericArgs::identity_for_item(self.tcx(), method);
        let declaration_args = self.tcx().mk_args_from_iter(
            identity.iter().take(parents).chain(operation_args.iter().skip(parents)),
        );
        let declaration_sig = self.tcx().instantiate_bound_regions_with_erased(
            self.tcx()
                .fn_sig(method)
                .instantiate(self.tcx(), declaration_args)
                .skip_normalization(),
        );
        if sig.inputs().len() != inputs.len()
            || sig.inputs().iter().any(|input| input.is_raw_ptr())
        {
            return Ok(None);
        }
        let render_ty = |ty: Ty<'tcx>| {
            self.lower
                .program
                .types
                .in_trait(owner, |types| types.signature_type(ty))
                .map(|mapped| super::traits::replace_type_token(&mapped, "BaSelf", "Self"))
                .map_err(|error| format!("trait operation type {ty}: {error}"))
        };
        // A fmt protocol method invoked inside an append-only formatter is
        // exactly the text it would write. The formatter object itself has
        // no representable state in Blood, so expose only the shared receiver
        // as the trait operation input. The witness adapter is limited to
        // implementations already proved to be infallible append-only fmt
        // bodies, which prevents custom formatter-state observations from
        // being erased.
        if fmt_protocol
            && inputs.len() == 2
            && inputs[1].text == "()"
        {
            if !implementor_ty.has_non_region_param() {
                let env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                if let Ok(Some(instance)) = ty::Instance::try_resolve(
                    self.tcx(),
                    env,
                    method,
                    operation_args,
                ) && let Ok(text) = self.eval_single_write_fmt(instance, &inputs[0])
                {
                    return Ok(Some(MirValue {
                        text,
                        ty: self.tcx().types.str_,
                        shape: MirShape::FormattedText,
                    }));
                }
            }
            let receiver_ty = render_ty(declaration_sig.inputs()[0])?;
            let method_name = self.tcx().item_name(method).as_str().to_owned();
            record_bound(self.lower);
            if hidden_param_bound {
                self.lower.hidden_format_traits.insert(owner);
            }
            self.lower.operations.push(Operation {
                owner,
                method,
                name: method_name.clone(),
                declaration: format!("fn {method_name}(arg0: {receiver_ty}) -> str"),
                result: "str".into(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                concrete_witness: false,
                nested_witness: None,
                byte_buffer_args: Vec::new(),
            });
            let owner_name = trait_name(self.tcx(), owner);
            return Ok(Some(MirValue {
                text: format!("{owner_name}.{method_name}({})", inputs[0].text),
                ty: self.tcx().types.str_,
                shape: MirShape::FormattedText,
            }));
        }
        if inputs.is_empty() && sig.output() == implementor_ty
            && let ty::Alias(_, alias) = implementor_ty.kind()
            && let ty::AliasTyKind::Projection { def_id: item } = alias.kind
            && alias.args.len() == 1
        {
            // Dispatch Self::make() on the trait that supplies the
            // associated type. An extra independent type parameter could
            // silently select a different implementation.
            let tcx = self.tcx();
            let provider = alias.args.type_at(0);
            let tr = tcx.parent(item);
            let function = &self.lower.program.functions[&self.lower.key];
            let declared = match provider.kind() {
                ty::Param(param) => {
                    let name = self.lower.ty(implementor_ty)?;
                    function.projection_sources.get(&name) == Some(&(tr, param.index, item))
                }
                ty::Alias(..) => function.nested_projections.contains_key(&implementor_ty),
                _ => false,
            };
            if !self.machine || !declared || output_ty != implementor_ty
                || crate::program::track_caller(tcx, method)
                || !self.mir_trait_bound_proven(tr, provider)
                || !crate::types::projection_copy(tcx, item)
            {
                return Ok(None);
            }
            let implementor = self.lower.ty(provider)?;
            let name = format!(
                "{}_{}",
                super::traits::snake_case(tcx.item_name(item).as_str()),
                tcx.item_name(method)
            );
            let result = projection_name(tcx, "Self", item);
            self.lower.operations.push(Operation {
                owner: tr,
                method,
                name: name.clone(),
                declaration: format!("fn {name}() -> {result}"),
                result,
                arg_count: 0,
                fallible: false,
                error_value: false,
                constant: false,
                projection: Some((item, operation_args)),
                method_types: Vec::new(),
                concrete_witness: false,
                nested_witness: None,
                byte_buffer_args: Vec::new(),
            });
            let call = format!("{}.{name}<{implementor}>()", trait_name(tcx, tr));
            return Ok(Some(self.value(call, output_ty)));
        }
        let mutable_inputs: Vec<usize> = sig
            .inputs()
            .iter()
            .enumerate()
            .filter_map(|(index, input)| {
                matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)).then_some(index)
            })
            .collect();
        // Machine mode already represents the sole mutable input as a stable
        // caller place, so a trait operation can write through that same
        // place. Structured/value mode has no write-through owner.
        if mutable_inputs.len() > 1
            || mutable_inputs.iter().any(|&index| {
                !self.machine || !matches!(inputs[index].shape, MirShape::MutablePlace)
            })
        {
            return Ok(None);
        }
        if matches!(sig.output().kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
            return Ok(None);
        }
        let mut params = Vec::new();
        for (index, input) in declaration_sig.inputs().iter().enumerate() {
            let mode = if mutable_inputs.contains(&index) { "mut " } else { "" };
            let Ok(rendered) = render_ty(*input) else {
                return Ok(None);
            };
            params.push(format!("{mode}arg{index}: {rendered}"));
        }
        let Ok(result) = render_ty(declaration_sig.output()) else {
            return Ok(None);
        };
        let method_symbol = self.tcx().item_name(method);
        let method_name = method_symbol.as_str();
        if method_name == "clone" && !self.tcx().is_lang_item(owner, LangItem::Clone) {
            return Ok(None);
        }
        let mut suffix = String::new();
        for (_, actual) in &method_types {
            let Ok(rendered) = self.lower.program.types.signature_type(*actual) else {
                return Ok(None);
            };
            suffix.push_str(&format!("_{rendered}").replace(|c: char| !c.is_ascii_alphanumeric(), "_"));
        }
        let base_name = if self.tcx().is_lang_item(owner, LangItem::Clone) && method_name == "clone" {
            "clone_op".to_string()
        } else {
            method_name.to_string()
        };
        let name = format!("{base_name}{suffix}");
        let shared_inputs: Vec<usize> = sig
            .inputs()
            .iter()
            .enumerate()
            .filter_map(|(index, input)| {
                matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Not)).then_some(index)
            })
            .collect();
        let shared_slice_output = matches!(
            sig.output().kind(),
            ty::Ref(_, inner, hir::Mutability::Not)
                if matches!(inner.kind(), ty::Slice(_) | ty::Str)
        );
        let deref_view = self.tcx().lang_items().deref_trait() == Some(owner)
            && method_name == "deref"
            && matches!(sig.output().kind(), ty::Ref(_, _, hir::Mutability::Not));
        let view_row = if shared_inputs.len() == 1 && (shared_slice_output || deref_view) {
            format!(" from {{ arg{} }}", shared_inputs[0])
        } else {
            String::new()
        };
        self.lower.operations.push(Operation {
            owner,
            method,
            name: name.clone(),
            declaration: format!("fn {name}({}) -> {result}{view_row}", params.join(", ")),
            result: result.clone(),
            arg_count: inputs.len(),
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types,
            concrete_witness: false,
            nested_witness: None,
            byte_buffer_args: Vec::new(),
        });
        let owner_name = trait_name(self.tcx(), owner);
        let implementor = if let ty::Param(param) = implementor_ty.kind() {
            type_param_name(param.name, param.index)
        } else {
            self.lower.ty(implementor_ty)?
        };
        let input_self = sig.inputs().iter().any(|input| input.peel_refs() == implementor_ty);
        let output_self = sig.output().peel_refs() == implementor_ty;
        let values = inputs
            .iter()
            .enumerate()
            .map(|(index, input)| {
                if mutable_inputs.contains(&index) {
                    // A `mut` input is an exclusive borrow with writeback: the
                    // callee mutates the caller's place in place. Cloning the
                    // operand first — the move-duplication the machine
                    // performs for values still live afterwards — would send
                    // every write into the temporary copy and silently drop
                    // the mutation (an infinite loop for iterator cursors).
                    // The mutable input is already proven a stable caller
                    // place above (MirShape::MutablePlace), so the original
                    // place text is used verbatim and any duplication wrapper
                    // is stripped.
                    let mut text = input.text.clone();
                    while let Some(inner) = text.strip_suffix(".clone()") {
                        text = inner.to_string();
                    }
                    format!("mut {text}")
                } else {
                    input.text.clone()
                }
            })
            .collect::<Vec<_>>()
            .join(", ");
        let call = if !input_self && output_self {
            format!("{owner_name}.{name}<{implementor}>({values})")
        } else if input_self {
            format!("{owner_name}.{name}({values})")
        } else {
            return Ok(None);
        };
        record_bound(self.lower);
        Ok(Some(MirValue {
            text: call,
            ty: output_ty,
            shape: MirShape::Plain,
        }))
    }

    fn nullary_trait_operation(
        &mut self,
        method: DefId,
        method_args: ty::GenericArgsRef<'tcx>,
        output_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let Some(method_trait) = self.tcx().trait_of_assoc(method) else {
            return Ok(None);
        };
        if self
            .tcx()
            .opt_associated_item(method)
            .is_some_and(|item| item.is_method())
        {
            return Ok(None);
        }
        let implementor_ty = method_args.type_at(0);
        if method_args
            .iter()
            .skip(1)
            .any(|arg| arg.as_type().is_some())
        {
            return Ok(None);
        }
        let raw_sig = self.tcx().fn_sig(method).instantiate_identity();
        let sig = self
            .tcx()
            .instantiate_bound_regions_with_erased(raw_sig.skip_normalization());
        let returns_self = matches!(sig.output().kind(), ty::Param(param) if param.index == 0);
        if sig.inputs().len() != 0 || !returns_self {
            return Ok(None);
        }
        let function = &self.lower.program.functions[&self.lower.key];
        let type_param = |param: ty::ParamTy| {
            if param.name == rustc_span::kw::SelfUpper {
                "BaSelf".into()
            } else {
                ident(param.name)
            }
        };
        let (owner, projection, implementor, output) = match implementor_ty.kind() {
            ty::Param(param) => {
                if !self.caller_has_param_trait(method_trait, *param) {
                    return Ok(None);
                }
                (method_trait, None, type_param(*param), "Self".into())
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                let outer = self.tcx().parent(assoc);
                let projection = projection_name(self.tcx(), param.name, assoc);
                if self.tcx().def_kind(outer) != hir::def::DefKind::Trait
                    || !function.traits.contains(&(outer, param.index))
                    || !function.projections.contains(&projection)
                {
                    return Ok(None);
                }
                (
                    outer,
                    Some(assoc),
                    type_param(*param),
                    projection_name(self.tcx(), "Self", assoc),
                )
            }
            _ => return Ok(None),
        };
        let method_name = self.tcx().item_name(method).as_str().to_owned();
        let name = if let Some(assoc) = projection {
            format!(
                "{}_{}",
                super::traits::snake_case(self.tcx().item_name(assoc).as_str()),
                method_name
            )
        } else {
            method_name
        };
        self.lower.operations.push(Operation {
            owner,
            method,
            name: name.clone(),
            declaration: format!("fn {name}() -> {output}"),
            result: output,
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: false,
            projection: projection.map(|assoc| (assoc, method_args)),
            method_types: Vec::new(),
            concrete_witness: false,
            nested_witness: None,
            byte_buffer_args: Vec::new(),
        });
        let owner_name = trait_name(self.tcx(), owner);
        Ok(Some(self.value(
            format!("{owner_name}.{name}<{implementor}>()"),
            output_ty,
        )))
    }

    // Resolve a shared-slice local through the immutable reborrows and copies
    // rustc inserts around inherent slice calls. The returned local is stable
    // for the whole body: exactly one whole write, with parameters counting as
    // their single initial write. Unknown constructions still prove the local
    // itself stable; reborrow/copy links are followed only when they are exact.
    fn slice_slot_mutably_escaped(&self, local: mir::Local) -> bool {
        self.body.basic_blocks.iter().any(|data| {
            data.statements.iter().any(|statement| {
                let mir::StatementKind::Assign(assign) = &statement.kind else {
                    return false;
                };
                match &assign.1 {
                    mir::Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
                    | mir::Rvalue::RawPtr(_, place) => place.local == local,
                    _ => false,
                }
            })
        })
    }

    fn shared_slice_source_local(&self, start: mir::Local) -> Option<mir::Local> {
        let mut current = start;
        for _ in 0..16 {
            if self.assignments(current) != 1
                || !crate::types::shared_slice(self.local_ty(current))
                || self.slice_slot_mutably_escaped(current)
            {
                return None;
            }
            if current.as_usize() != 0 && current.as_usize() <= self.body.arg_count {
                return Some(current);
            }
            let mut assignment = None;
            for data in self.body.basic_blocks.iter() {
                for statement in &data.statements {
                    let mir::StatementKind::Assign(assign) = &statement.kind else {
                        continue;
                    };
                    if assign.0.as_local() == Some(current) {
                        assignment = Some(&assign.1);
                        break;
                    }
                    if assignment.is_some() {
                        break;
                    }
                }
                if assignment.is_some() {
                    break;
                }
            }
            let next = match assignment {
                Some(mir::Rvalue::Use(mir::Operand::Copy(place) | mir::Operand::Move(place), _))
                    if place.projection.is_empty() =>
                {
                    Some(place.local)
                }
                Some(mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place))
                    if place.projection.as_slice() == [mir::PlaceElem::Deref] =>
                {
                    Some(place.local)
                }
                _ => None,
            };
            match next {
                Some(next) if next != current => current = next,
                _ => return Some(current),
            }
        }
        None
    }

    fn operand_shared_slice_source(&self, operand: &mir::Operand<'tcx>) -> Option<mir::Local> {
        let place = operand.place()?;
        if !place.projection.is_empty() {
            return None;
        }
        self.shared_slice_source_local(place.as_local()?)
    }

    // Validate that a boolean switch operand is the single Eq assignment in
    // this body. This deliberately does not evaluate the Eq operands again:
    // the shape attached while evaluating that assignment is the evidence.
    fn current_eq_assignment(&self, local: mir::Local) -> bool {
        let mut current = local;
        for _ in 0..16 {
            if self.body.local_decls[current].ty != self.tcx().types.bool || self.assignments(current) != 1 {
                return false;
            }
            let mut assignment = None;
            for data in self.body.basic_blocks.iter() {
                for statement in &data.statements {
                    let mir::StatementKind::Assign(assign) = &statement.kind else {
                        continue;
                    };
                    if assign.0.as_local() == Some(current) {
                        assignment = Some(&assign.1);
                        break;
                    }
                }
                if assignment.is_some() {
                    break;
                }
            }
            match assignment {
                Some(mir::Rvalue::BinaryOp(mir::BinOp::Eq, _)) => return true,
                Some(mir::Rvalue::Use(mir::Operand::Copy(place) | mir::Operand::Move(place), _))
                    if place.projection.is_empty() && place.local != current =>
                {
                    current = place.local;
                }
                _ => return false,
            }
        }
        false
    }

    fn slice_length_source(&self, discr: &mir::Operand<'tcx>) -> Option<mir::Local> {
        let local = discr.place()?.as_local()?;
        if self.body.local_decls[local].ty != self.tcx().types.usize || self.assignments(local) != 1 {
            return None;
        }
        for stmt in self.body.basic_blocks.iter().flat_map(|block| &block.statements) {
            if let mir::StatementKind::Assign(assign) = &stmt.kind
                && assign.0.as_local() == Some(local)
                && let mir::Rvalue::UnaryOp(mir::UnOp::PtrMetadata, input) = &assign.1
            {
                let source = input.place()?.as_local()?;
                let ty::Ref(_, inner, hir::Mutability::Not) = self.local_ty(source).kind() else {
                    return None;
                };
                return (inner.is_slice()
                    && self.assignments(source) == 1
                    && !self.slice_slot_mutably_escaped(source))
                .then_some(source);
            }
        }
        None
    }

    fn eval_constrained_block(
        &mut self,
        target: mir::BasicBlock,
        env: HashMap<mir::Local, MirValue<'tcx>>,
        gas: &mut usize,
        path: &mut HashSet<mir::BasicBlock>,
        constraint: Option<(String, Ty<'tcx>, Vec<u128>)>,
    ) -> Result<MirValue<'tcx>, String> {
        let constrained = constraint.is_some();
        if let Some(constraint) = constraint {
            self.enum_constraints.push(constraint);
        }
        let result = self.eval_block(target, env, gas, path);
        if constrained {
            self.enum_constraints.pop();
        }
        result
    }

    fn switch_expression(
        &mut self,
        discr: &mir::Operand<'tcx>,
        targets: &mir::SwitchTargets,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
        gas: &mut usize,
        path: &mut HashSet<mir::BasicBlock>,
    ) -> Result<MirValue<'tcx>, String> {
        let length_of = self.slice_length_source(discr);
        let discr_operand = discr;
        let discr = self.eval_operand(discr_operand, env)?;
        let length_equality = if let MirShape::SliceLenEq { source, width, frame } = &discr.shape
            && *frame == self.frame
        {
            let stable_discr = discr_operand
                .place()
                .and_then(|place| place.as_local())
                .is_some_and(|local| self.current_eq_assignment(local));
            (stable_discr && self.shared_slice_source_local(*source).is_some())
                .then_some((*source, *width))
        } else {
            None
        };
        if self.fmt_tail
            && let Some(tag) = Self::scalar_const(&discr.shape)
        {
            return self.eval_block(targets.target_for_value(tag), env.clone(), gas, path);
        }
        if Self::shape_has_address(&discr.shape) {
            return Err("mir observable address switch".into());
        }
        let mut targets_iter = targets.iter();
        let mut cases = Vec::new();
        for (value, target) in &mut targets_iter {
            cases.push((value, target));
        }
        let otherwise = targets.otherwise();
        let width = self.lower.scalar_width(discr.ty).ok_or("mir switch type")?;
        let suffix = self.lower.ty(discr.ty)?;
        let literals = cases
            .iter()
            .map(|(value, _)| self.lower.render_scalar(discr.ty, *value, width, &suffix))
            .collect::<Result<Vec<_>, _>>()?;
        if cases.len() == 1 {
            let target = cases[0].1;
            let mut then_env = env.clone();
            if let Some(source) = length_of
                && let Some(slice) = then_env.get_mut(&source)
                && let Ok(width) = u64::try_from(cases[0].0)
                && matches!(slice.shape, MirShape::Plain)
            {
                slice.shape = MirShape::FixedSlice(width);
            }
            let mut else_env = env.clone();
            if let Some((source, width)) = length_equality
                && target != otherwise
                && cases.len() == 1
            {
                let branch_env = if cases[0].0 == 1 {
                    Some(&mut then_env)
                } else if cases[0].0 == 0 {
                    Some(&mut else_env)
                } else {
                    None
                };
                if let Some(branch_env) = branch_env
                    && let Some(slice) = branch_env.get_mut(&source)
                    && matches!(slice.shape, MirShape::Plain)
                {
                    slice.shape = MirShape::FixedSlice(width);
                }
            }
            let then = self.eval_block(target, then_env, gas, path)?;
            let otherwise = self.eval_block(otherwise, else_env, gas, path)?;
            if Self::shape_has_layout_constant(&then.shape)
                || Self::shape_has_layout_constant(&otherwise.shape)
            {
                return Err("mir layout constant branch".into());
            }
            let shape = if self.fmt_tail {
                match (&then.shape, &otherwise.shape) {
                    (MirShape::FormattedText, MirShape::FormattedText) => MirShape::FormattedText,
                    (MirShape::FormattedText, _) if matches!(otherwise.shape, MirShape::Diverging) || otherwise.ty.is_never() => MirShape::FormattedText,
                    (_, MirShape::FormattedText) if matches!(then.shape, MirShape::Diverging) || then.ty.is_never() => MirShape::FormattedText,
                    _ => return Err("fmt dynamic branch write".into()),
                }
            } else {
                MirShape::Plain
            };
            return Ok(MirValue {
                text: format!(
                    "(if {} == {} {{ {} }} else {{ {} }})",
                    discr.text, literals[0], then.text, otherwise.text
                ),
                ty: then.ty,
                shape,
            });
        }
        let base_constraint = match &discr.shape {
            MirShape::EnumTag {
                base_text,
                base_ty,
                allowed,
            } => Some((base_text.clone(), *base_ty, allowed.clone())),
            _ => None,
        };
        let all_variants = base_constraint.as_ref().and_then(|(_, base_ty, _)| {
            let ty::Adt(def, _) = base_ty.peel_refs().kind() else {
                return None;
            };
            def.is_enum().then(|| {
                def.discriminants(self.tcx())
                    .map(|(_, discr)| discr.val)
                    .collect::<Vec<_>>()
            })
        });
        let runtime_allowed = base_constraint
            .as_ref()
            .and_then(|(_, _, allowed)| allowed.clone());
        let possible = |value: u128| {
            runtime_allowed
                .as_ref()
                .is_none_or(|allowed| allowed.contains(&value))
        };
        let case_values = cases.iter().map(|(value, _)| *value).collect::<Vec<_>>();
        let otherwise_possible = runtime_allowed.as_ref().is_none_or(|allowed| {
            allowed.iter().any(|value| !case_values.contains(value))
        });
        let constrained = |values: Vec<u128>| {
            let (base_text, base_ty, prior) = base_constraint.clone()?;
            let all = all_variants.clone()?;
            let prior = prior.unwrap_or(all);
            let values = values
                .into_iter()
                .filter(|value| prior.contains(value))
                .collect::<Vec<_>>();
            Some((base_text, base_ty, values))
        };
        let otherwise_values = all_variants.as_ref().map(|all| {
            all.iter()
                .copied()
                .filter(|value| !case_values.contains(value))
                .collect::<Vec<_>>()
        });
        let mut expr = if otherwise_possible {
            Some(self.eval_constrained_block(
                otherwise,
                env.clone(),
                gas,
                path,
                otherwise_values.and_then(constrained),
            )?)
        } else {
            None
        };
        for ((value, target), literal) in cases.iter().zip(&literals).rev() {
            if !possible(*value) {
                continue;
            }
            let arm_env = env.clone();
            let arm = self.eval_constrained_block(
                *target,
                arm_env,
                gas,
                path,
                constrained(vec![*value]),
            )?;
            let Some(previous) = expr else {
                expr = Some(arm);
                continue;
            };
            if Self::shape_has_layout_constant(&arm.shape)
                || Self::shape_has_layout_constant(&previous.shape)
            {
                return Err("mir layout constant branch".into());
            }
            let shape = if self.fmt_tail {
                match (&arm.shape, &previous.shape) {
                    (MirShape::FormattedText, MirShape::FormattedText) => MirShape::FormattedText,
                    (MirShape::FormattedText, _) if matches!(previous.shape, MirShape::Diverging) || previous.ty.is_never() => MirShape::FormattedText,
                    (_, MirShape::FormattedText) if matches!(arm.shape, MirShape::Diverging) || arm.ty.is_never() => MirShape::FormattedText,
                    _ => return Err("fmt dynamic branch write".into()),
                }
            } else {
                MirShape::Plain
            };
            expr = Some(MirValue {
                text: format!(
                    "(if {} == {literal} {{ {} }} else {{ {} }})",
                    discr.text, arm.text, previous.text
                ),
                ty: arm.ty,
                shape,
            });
        }
        return expr.ok_or_else(|| "mir impossible switch".into());
    }

    // A dependency can wrap str::trim_matches in a tiny function. rustc
    // passes a noncapturing closure as a zero-sized constant. Inspect its
    // actual MIR, admitting only scalar comparisons and boolean control flow.
    fn trim_predicate(&mut self, operand: &mir::Operand<'tcx>) -> Code {
        let tcx = self.tcx();
        let ty::Closure(id, args) = *self.place_ty_of(operand).kind() else {
            return Err("mir trim predicate".into());
        };
        if !matches!(operand, mir::Operand::Constant(_))
            || !args.as_closure().upvar_tys().is_empty()
            || !tcx.is_mir_available(id)
        {
            return Err("mir trim capture".into());
        }
        let body = tcx.optimized_mir(id);
        if body.arg_count != 2
            || !body.return_ty().is_bool()
            || !body.local_decls[mir::Local::from_usize(2)].ty.is_char()
        {
            return Err("mir trim signature".into());
        }
        for data in body.basic_blocks.iter() {
            if !matches!(
                data.terminator().kind,
                mir::TerminatorKind::Goto { .. }
                    | mir::TerminatorKind::SwitchInt { .. }
                    | mir::TerminatorKind::Return
            ) {
                return Err("mir trim predicate control flow".into());
            }
            for statement in &data.statements {
                if let mir::StatementKind::Assign(assign) = &statement.kind {
                    let (place, value) = &**assign;
                    let ty = body.local_decls[place.local].ty;
                    if !(ty.is_char() || ty.is_bool())
                        || !matches!(
                            value,
                            mir::Rvalue::Use(..)
                                | mir::Rvalue::BinaryOp(
                                    mir::BinOp::Eq
                                        | mir::BinOp::Ne
                                        | mir::BinOp::Lt
                                        | mir::BinOp::Le
                                        | mir::BinOp::Gt
                                        | mir::BinOp::Ge,
                                    _
                                )
                        )
                    {
                        return Err("mir trim predicate expression".into());
                    }
                }
            }
        }
        let scalar = self.value("baScalar".into(), tcx.types.char);
        let mut nested = MirInline {
            lower: self.lower,
            body,
            args,
            depth: self.depth + 1,
            frame: MirInline::next_frame(),
            aliases: Default::default(),
            alias_shapes: Default::default(),
            closures: Default::default(),
            closure_refs: Default::default(),
            affine_aliases: Default::default(),
            machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        let env = HashMap::from([(mir::Local::from_usize(2), scalar)]);
        let test = nested.eval_block(mir::BasicBlock::ZERO, env, &mut 64, &mut HashSet::new())?;
        Ok(format!("{{ (baScalar: u32) -> bool => {} }}", test.text))
    }

    // A value construction with no externally visible effect when a panic
    // branch is erased to a trap. Calls are not inert unless their MIR is
    // recursively proven to be inert as well.
    fn inert_rvalue(&self, rvalue: &mir::Rvalue<'tcx>) -> bool {
        match rvalue {
            mir::Rvalue::Use(..)
            | mir::Rvalue::Repeat(..)
            | mir::Rvalue::Ref(..)
            | mir::Rvalue::RawPtr(..)
            | mir::Rvalue::Cast(..)
            | mir::Rvalue::BinaryOp(..)
            | mir::Rvalue::UnaryOp(..)
            | mir::Rvalue::Discriminant(..)
            | mir::Rvalue::Aggregate(..)
            | mir::Rvalue::CopyForDeref(..)
            | mir::Rvalue::WrapUnsafeBinder(..)
            | mir::Rvalue::Reborrow(..) => true,
            mir::Rvalue::ThreadLocalRef(_) => false,
        }
    }

    fn inert_statement(&self, statement: &mir::Statement<'tcx>) -> bool {
        match &statement.kind {
            mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => true,
            mir::StatementKind::Assign(assign) => {
                let (dest, rvalue) = &**assign;
                dest.projection.is_empty() && self.inert_rvalue(rvalue)
            }
            mir::StatementKind::Nop | mir::StatementKind::FakeRead(_) => true,
            _ => false,
        }
    }

    fn mir_has_loop(body: &mir::Body<'tcx>) -> bool {
        fn visit(
            body: &mir::Body<'_>,
            block: mir::BasicBlock,
            state: &mut HashMap<mir::BasicBlock, u8>,
        ) -> bool {
            match state.get(&block).copied().unwrap_or(0) {
                1 => return true,
                2 => return false,
                _ => {}
            }
            state.insert(block, 1);
            for target in body.basic_blocks[block].terminator().successors() {
                if visit(body, target, state) {
                    return true;
                }
            }
            state.insert(block, 2);
            false
        }

        let mut state = HashMap::new();
        body.basic_blocks
            .indices()
            .any(|block| state.get(&block).copied().unwrap_or(0) == 0 && visit(body, block, &mut state))
    }

    // Prove the optional formatting payload of a primitive assertion is
    // statically `None` in the current block. Cross-block dataflow remains
    // conservative; this only recognizes the compiler-expanded assertion
    // shape where `Option::<fmt::Arguments>::None` is materialized immediately
    // before the diverging panic call.
    fn local_option_none(&self, place: mir::Place<'tcx>, block: mir::BasicBlock) -> bool {
        if !place.projection.is_empty() {
            return false;
        }
        let ty = self.instantiate(self.body.local_decls[place.local].ty);
        if !ty.ty_adt_def().is_some_and(|def| self.tcx().is_lang_item(def.did(), LangItem::Option)) {
            return false;
        }
        for statement in self.body.basic_blocks[block].statements.iter().rev() {
            let mir::StatementKind::Assign(assign) = &statement.kind else {
                continue;
            };
            if assign.0.local != place.local {
                continue;
            }
            if !assign.0.projection.is_empty() {
                return false;
            }
            return matches!(
                &assign.1,
                mir::Rvalue::Aggregate(kind, operands)
                    if operands.is_empty()
                        && matches!(&**kind, mir::AggregateKind::Adt(_, variant, ..) if variant.as_usize() == 0)
            );
        }
        false
    }

    fn terminal_panic_entry(&self, id: DefId, args: ty::GenericArgsRef<'tcx>) -> bool {
        let raw_sig = self.tcx().fn_sig(id).instantiate(self.tcx(), args);
        let sig = self
            .tcx()
            .instantiate_bound_regions_with_erased(raw_sig.skip_normalization());
        let panic_entry = [
            rustc_span::sym::panic_fmt,
            rustc_span::sym::panic_impl,
            rustc_span::sym::panic_display,
            rustc_span::sym::panic_bounds_check,
            rustc_span::sym::panic_nounwind,
            rustc_span::sym::panic_cannot_unwind,
            rustc_span::sym::panic_misaligned_pointer_dereference,
            rustc_span::sym::panic_null_pointer_dereference,
            rustc_span::sym::panic_null_reference_constructed,
        ]
        .iter()
        .any(|sym| self.tcx().is_diagnostic_item(*sym, id));
        let lang_entry = self.tcx().is_lang_item(id, LangItem::Panic)
            || self.tcx().is_lang_item(id, LangItem::PanicFmt)
            || self.tcx().is_lang_item(id, LangItem::ConstPanicFmt);
        (panic_entry || lang_entry) && sig.output().is_never()
    }

    fn inert_call_for_divergence(&self, func_ty: Ty<'tcx>, depth: usize) -> bool {
        if depth >= 5 {
            return false;
        }
        let ty::FnDef(id, _) = *func_ty.kind() else {
            return false;
        };
        if self.tcx().intrinsic(id).is_some() || !self.tcx().is_mir_available(id) {
            return false;
        }
        let body = self.tcx().optimized_mir(id);
        if Self::mir_has_loop(body) {
            return false;
        }
        body.basic_blocks.iter().all(|data| {
            data.statements.iter().all(|statement| self.inert_statement(statement))
                && match &data.terminator().kind {
                    mir::TerminatorKind::Call { func, target, .. } => {
                        let func_ty = func.ty(&body.local_decls, self.tcx());
                        if target.is_none() {
                            let ty::FnDef(id, args) = *func_ty.kind() else {
                                return false;
                            };
                            self.terminal_panic_entry(id, args.skip_binder())
                        } else {
                            self.inert_call_for_divergence(func_ty, depth + 1)
                        }
                    }
                    mir::TerminatorKind::Drop { place, .. } => {
                        let ty = place.ty(&body.local_decls, self.tcx()).ty;
                        let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                        !ty.needs_drop(self.tcx(), typing_env)
                    }
                    mir::TerminatorKind::Goto { .. }
                    | mir::TerminatorKind::SwitchInt { .. }
                    | mir::TerminatorKind::Assert { .. }
                    | mir::TerminatorKind::Return
                    | mir::TerminatorKind::Unreachable
                    | mir::TerminatorKind::FalseEdge { .. }
                    | mir::TerminatorKind::FalseUnwind { .. }
                    | mir::TerminatorKind::UnwindResume
                    | mir::TerminatorKind::UnwindTerminate(_) => true,
                    _ => false,
                }
        })
    }

    // Whether control entering this block can never reach a normal Return,
    // using only inert data construction before the divergence. A loop is not
    // a panic: it is nontermination and must not become a trap. Likewise a
    // never-returning user function may have arbitrary effects and is not a
    // compiler panic entry point.
    fn must_diverge(
        &self,
        start: mir::BasicBlock,
        visited: &mut HashSet<mir::BasicBlock>,
    ) -> bool {
        if !visited.insert(start) {
            return false;
        }
        let data = &self.body.basic_blocks[start];
        let result = data.statements.iter().all(|statement| self.inert_statement(statement))
            && match &data.terminator().kind {
                mir::TerminatorKind::Return => false,
                mir::TerminatorKind::Unreachable
                | mir::TerminatorKind::UnwindResume
                | mir::TerminatorKind::UnwindTerminate(_) => true,
                mir::TerminatorKind::Goto { target }
                | mir::TerminatorKind::Assert { target, .. }
                | mir::TerminatorKind::FalseEdge { real_target: target, .. }
                | mir::TerminatorKind::FalseUnwind { real_target: target, .. } => {
                    self.must_diverge(*target, visited)
                }
                mir::TerminatorKind::Drop { place, target, .. } => {
                    let ty = place.ty(&self.body.local_decls, self.tcx()).ty;
                    let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                    !ty.needs_drop(self.tcx(), typing_env) && self.must_diverge(*target, visited)
                }
                mir::TerminatorKind::SwitchInt { targets, .. } => targets
                    .all_targets()
                    .iter()
                    .all(|target| self.must_diverge(*target, &mut visited.clone())),
                mir::TerminatorKind::Call { func, target, .. } => {
                    let func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
                    match target {
                        Some(target) => {
                            self.inert_call_for_divergence(func_ty, 0)
                                && self.must_diverge(*target, visited)
                        }
                        None => {
                            let ty::FnDef(id, args) = *func_ty.kind() else {
                                visited.remove(&start);
                                return false;
                            };
                            self.terminal_panic_entry(id, args.skip_binder())
                        }
                    }
                }
                _ => false,
            };
        visited.remove(&start);
        result
    }

    // After an effectful call result is bound once, structural tuple values
    // must be read as projections of that binding. Keeping the original field
    // expressions would duplicate the arithmetic and its assertions.
    fn rebound_shape(value: &MirValue<'tcx>, root: &str) -> Result<MirValue<'tcx>, String> {
        match value.shape.clone() {
            MirShape::Plain => Ok(MirValue {
                text: root.into(),
                ty: value.ty,
                shape: MirShape::Plain,
            }),
            MirShape::Tuple(fields) => {
                let mut rebound = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    rebound.push(Self::rebound_shape(field, &format!("({root}).{index}"))?);
                }
                Ok(MirValue {
                    text: root.into(),
                    ty: value.ty,
                    shape: MirShape::Tuple(rebound),
                })
            }
            _ => Err(format!("mir checked call shaped result {}", value.ty)),
        }
    }

    // Update the snapshot of this owner, never a reference into another
    // value. EmptyPartial proves all omitted fields are None and none of
    // the represented fields have a destructor. Keep that proof only for
    // direct stores of Copy data to a represented field.
    fn update_partial_field(
        &mut self,
        dest: mir::Place<'tcx>,
        rhs: &mir::Rvalue<'tcx>,
        env: &mut HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<(), String> {
        let [mir::PlaceElem::Field(field, _)] = dest.projection.as_slice() else {
            return Err("mir place write".into());
        };
        let ty = self.local_ty(dest.local);
        let field_ty = self.place_ty(dest);
        let Some(owner) = env.get(&dest.local) else {
            return Err("mir uninitialized partial write".into());
        };
        if self.machine
            || owner.ty != ty
            || !matches!(owner.shape, MirShape::EmptyPartial)
            || self.assignments(dest.local) != 1
            || !self.machine_erased_copy(field_ty, 0)
            || !matches!(rhs, mir::Rvalue::Use(op, _) if op.place().is_some_and(|p| p.as_local().is_some()))
            || !self.partial_view_field_inclusion(ty, rustc_abi::VariantIdx::ZERO)
                .is_some_and(|included| included[field.as_usize()])
        {
            return Err("mir place write".into());
        }
        let def = ty.ty_adt_def().ok_or("mir partial field owner")?;
        let name = ident(def.non_enum_variant().fields[*field].name);
        let value = self.eval_rvalue(rhs, field_ty, env)?;
        if value.ty != field_ty {
            return Err("mir partial field type".into());
        }
        let temp = self.lower.unique_local(format!("baPartial{}", dest.local.as_u32()));
        let text = block(&[
            format!("let {temp} = {}", owner.text),
            format!("{temp}.{name} = {}", value.text),
            temp,
        ]);
        env.insert(dest.local, MirValue { text, ty, shape: MirShape::EmptyPartial });
        Ok(())
    }

    fn eval_block(
        &mut self,
        start: mir::BasicBlock,
        mut env: HashMap<mir::Local, MirValue<'tcx>>,
        gas: &mut usize,
        path: &mut HashSet<mir::BasicBlock>,
    ) -> Result<MirValue<'tcx>, String> {
        if *gas == 0 {
            return Err("mir expansion limit".into());
        }
        *gas -= 1;
        if !path.insert(start) {
            return Err("mir loop".into());
        }
        let data = &self.body.basic_blocks[start];
        if self.must_diverge(start, &mut HashSet::new()) {
            path.remove(&start);
            return Ok(self.diverging(self.instantiate(self.body.return_ty())));
        }
        for statement in &data.statements {
            match &statement.kind {
                mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => (),
                mir::StatementKind::Assign(assign) => {
                    let (dest, rvalue) = &**assign;
                    if !dest.projection.is_empty() {
                        self.update_partial_field(*dest, rvalue, &mut env)?;
                        continue;
                    }
                    let ty = self.local_ty(dest.local);
                    let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                    let value = self.eval_rvalue(rvalue, ty, &env)?;
                    // First assignment rules out replacing a live value, but
                    // the assigned value itself must also be safe to discard.
                    let inert_init = value.ty == ty
                        && (self.representation_empty_mir_value(&value)
                            || matches!(value.shape, MirShape::EmptyPartial))
                        && self.assignments(dest.local) == 1;
                    if ty.needs_drop(self.tcx(), typing_env)
                        && !inert_init
                        && !(dest.local == mir::RETURN_PLACE
                            && ((env.values().any(|v| matches!(v.shape, MirShape::FormattedText))
                                && self.lower.program.types.cloneable_data(ty))
                                || !env.contains_key(&dest.local)))
                        && !((self.boxed_slice(ty).is_some() || self.lower.program.types.boxed_value(ty).is_some())
                            && matches!(rvalue, mir::Rvalue::Use(mir::Operand::Copy(_), _)))
                    {
                        return Err("mir drop-bearing assignment".into());
                    }
                    env.insert(dest.local, value);
                }
                mir::StatementKind::Nop | mir::StatementKind::FakeRead(_) => (),
                _ => return Err("mir statement".into()),
            }
        }
        if self.fmt_tail
            && !matches!(
                data.terminator().kind,
                mir::TerminatorKind::Goto { .. }
                    | mir::TerminatorKind::SwitchInt { .. }
                    | mir::TerminatorKind::Call { .. }
                    | mir::TerminatorKind::Return
            )
        {
            path.remove(&start);
            return Err("fmt effectful control flow".into());
        }
        match &data.terminator().kind {
            mir::TerminatorKind::Goto { target } => {
                let out = self.eval_block(*target, env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Return => {
                path.remove(&start);
                env.get(&mir::RETURN_PLACE)
                    .filter(|result| !Self::shape_has_address(&result.shape))
                    .cloned()
                    .ok_or_else(|| "mir return value".into())
            }
            mir::TerminatorKind::Unreachable => {
                path.remove(&start);
                Ok(self.diverging(self.instantiate(self.body.return_ty())))
            }
            mir::TerminatorKind::SwitchInt { discr, targets } => {
                let out = self.switch_expression(discr, targets, &env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Assert {
                cond,
                expected,
                msg,
                target,
                ..
            } => {
                // Every MIR assert is a potential panic, even when the value
                // is discarded later. Preserve that effect in nested calls.
                self.has_bounds_check = true;
                // A transparent array wrapper has exactly the alignment of its
                // element. When rustc proves that a slice element pointer is
                // reinterpreted as that wrapper, the compiler-inserted
                // alignment validity check is therefore tautological for every
                // defined execution. This matters for generic elements whose
                // numeric alignment cannot be const-evaluated in the caller.
                let mut transparent_alignment_proof = false;
                if let mir::AssertMessage::MisalignedPointerDereference { required, found } = msg.as_ref()
                    && *expected
                    && let mir::Operand::Constant(required_const) = required
                {
                    let required_konst: mir::Const<'tcx> = self.instantiate(required_const.const_);
                    if let mir::Const::Unevaluated(unevaluated, _) = required_konst
                        && self.tcx().is_lang_item(unevaluated.def, LangItem::AlignOf)
                        && let Some(wrapper) = unevaluated.args.iter().find_map(|arg| arg.as_type())
                        && let Some(layout) = super::transparent::transparent_array(self.tcx(), wrapper)
                        && let Ok(found_value) = self.eval_operand(found, &env)
                        && let MirShape::SliceAddress { element, .. } = found_value.shape
                    {
                        transparent_alignment_proof = layout.element == element;
                    }
                }
                if transparent_alignment_proof {
                    let next = self.eval_block(*target, env, gas, path);
                    path.remove(&start);
                    return next;
                }
                let cond = match self.eval_operand(cond, &env) {
                    Ok(cond) => cond,
                    Err(error) => {
                        path.remove(&start);
                        return Err(error);
                    }
                };
                let next = self.eval_block(*target, env, gas, path);
                path.remove(&start);
                let next = next?;
                return Ok(MirValue {
                    text: format!("{{ assert {} == {expected}\n{}\n}}", cond.text, next.text),
                    ty: next.ty,
                    shape: next.shape,
                });
            }
            mir::TerminatorKind::Drop { place, target, .. } => {
                let ty = self.place_ty(*place);
                let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                if ty.needs_drop(self.tcx(), typing_env)
                    && self.lower.program.types.has_observable_drop(ty, ty::TypingEnv::post_analysis(self.tcx(), self.lower.id))
                {
                    path.remove(&start);
                    return Err(format!("mir observable drop {ty}"));
                }
                let out = self.eval_block(*target, env, gas, path);
                path.remove(&start);
                out
            }
            mir::TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                ..
            } => {
                let func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
                let ty::FnDef(id, nested_args) = *func_ty.kind() else {
                    return Err("mir indirect call".into());
                };
                let nested_args = nested_args.skip_binder();
                if target.is_none() {
                    // Only primitive length formatting and a constant message:
                    // user Debug impls or dynamic formatting could run code.
                    let length_assertion = !id.is_local()
                        && self.tcx().def_path_str(id) == "core::panicking::assert_failed"
                        && nested_args.types().eq([self.tcx().types.usize; 2])
                        && match args.as_ref() {
                            [_, _, _, message] if matches!(message.node, mir::Operand::Constant(_)) => true,
                            [_, _, _, message] => match &message.node {
                                mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                                    self.local_option_none(*place, start)
                                }
                                _ => false,
                            },
                            _ => false,
                        };
                    if !length_assertion && !self.terminal_panic_entry(id, nested_args) {
                        return Err("mir diverging dependency call".into());
                    }
                    self.has_bounds_check |= length_assertion;
                    // MIR call operands are place reads or constants, so no
                    // effect is hidden by not materializing the panic payload.
                    // Every earlier call or write in the panic branch has
                    // already been evaluated or rejected above.
                    path.remove(&start);
                    return Ok(self.diverging(self.local_ty(destination.local)));
                }
                let mut fmt_write_values = None;
                if self.fmt_tail && args.len() == 2 {
                    let first_node = args[0].node.clone();
                    let second_node = args[1].node.clone();
                    if let (Ok(first), Ok(write)) = (
                        self.eval_operand(&first_node, &env),
                        self.eval_operand(&second_node, &env),
                    ) {
                        let write_fmt = self.is_formatter_write_fmt(id, first.ty)
                            && matches!(write.shape, MirShape::FormatArgumentsText);
                        let write_str = self.is_formatter_write_str(id, first.ty);
                        let display_delegate = self.tcx().trait_of_assoc(id)
                            .is_some_and(|tr| self.tcx().is_diagnostic_item(sym::Display, tr))
                            && second_node.place().and_then(|p| p.as_local()) == Some(mir::Local::from_usize(2))
                            && first.ty.is_ref()
                            && nested_args.type_at(0) == first.ty.peel_refs();
                        if write_fmt || write_str || display_delegate {
                            fmt_write_values = Some((first, write, display_delegate));
                        }
                    }
                }
                if self.fmt_tail
                    && let Some((first, mut write, display_delegate)) = fmt_write_values
                {
                    let direct_tail = destination.as_local() == Some(mir::RETURN_PLACE)
                        && target.is_some_and(|next| self.tail_returns(self.body, next));
                    if !direct_tail && destination.projection.is_empty() {
                        // A match arm often stores the infallible write result in
                        // a temporary before the join. Carry exactly one write as
                        // text through that temporary; a second write would need
                        // concatenation and remains rejected below.
                        if env.values().any(|value| matches!(value.shape, MirShape::FormattedText)) {
                            return Err("fmt multiple writes".into());
                        }
                    } else if !direct_tail {
                        return Err("fmt non-tail call".into());
                    }
                    if Self::shape_has_address(&first.shape) || Self::shape_has_address(&write.shape) {
                        return Err("mir observable address call".into());
                    }
                    if self.is_formatter_write_fmt(id, first.ty)
                        && matches!(write.shape, MirShape::FormatArgumentsText)
                    {
                        // Arguments were already rendered as one append-only
                        // memory buffer; write_fmt appends exactly those bytes.
                        write = self.value(
                            format!("(({}).text).clone()", write.text),
                            self.tcx().types.str_,
                        );
                    } else if !self.is_formatter_write_str(id, first.ty) {
                        // Delegation must forward the original formatter directly.
                        if !display_delegate {
                            return Err("fmt write or effect".into());
                        }
                        let text = self.adt_display_text(&first)?;
                        write = self.value(text, self.tcx().types.str_);
                    }
                    write.shape = MirShape::FormattedText;
                    if direct_tail {
                        path.remove(&start);
                        return Ok(write);
                    }
                    let Some(next) = target else {
                        return Err("fmt diverging write".into());
                    };
                    env.insert(destination.local, write);
                    let out = self.eval_block(*next, env, gas, path);
                    path.remove(&start);
                    return out;
                }
                if let [source, pattern] = args.as_ref()
                    && self.place_ty_of(&source.node).peel_refs().is_str()
                    && self.tcx().crate_name(id.krate).as_str() == "core"
                    && self.tcx().trait_of_assoc(id).is_none()
                    && let name = self.tcx().item_name(id)
                    && matches!(
                        name.as_str(),
                        "trim_matches" | "trim_start_matches" | "trim_end_matches"
                    )
                    && destination.projection.is_empty()
                    && let Some(next) = target
                {
                    let text = self.eval_operand(&source.node, &env)?.text;
                    let test = if self.place_ty_of(&pattern.node).is_char() {
                        let ch = self.eval_operand(&pattern.node, &env)?.text;
                        format!("{{ (baScalar: u32) -> bool => baScalar == {ch} }}")
                    } else {
                        self.trim_predicate(&pattern.node)?
                    };
                    self.lower.helper("baTrimBy");
                    let left = name.as_str() != "trim_end_matches";
                    let right = name.as_str() != "trim_start_matches";
                    let code = format!("baTrimBy({text}, {left}, {right}, {test})");
                    env.insert(
                        destination.local,
                        self.value(code, self.local_ty(destination.local)),
                    );
                    let out = self.eval_block(*next, env, gas, path);
                    path.remove(&start);
                    return out;
                }
                let mut inputs = Vec::new();
                for operand in args.iter() {
                    let input = self.eval_operand(&operand.node, &env)?;
                    if Self::shape_has_address(&input.shape) {
                        return Err("mir observable address call".into());
                    }
                    inputs.push(input);
                }
                if let [receiver, value] = inputs.as_slice()
                    && let Some(finite) = self.lower.decimal_method_kind(id, receiver.ty)
                    && destination.projection.is_empty()
                    && let Some(next) = target
                {
                    let text = self.lower.decimal_scalar_text(value.ty, value.text.clone(), finite)?;
                    env.insert(
                        destination.local,
                        MirValue {
                            text,
                            ty: self.local_ty(destination.local),
                            shape: MirShape::Plain,
                        },
                    );
                    let out = self.eval_block(*next, env, gas, path);
                    path.remove(&start);
                    return out;
                }
                // Once formatting has produced an owned String, use the
                // actual translated local consumer. Only a direct tail call
                // can carry an effectful expression through the inliner.
                let tail = destination.local == mir::RETURN_PLACE
                    && destination.projection.is_empty()
                    && target.is_some_and(|next| self.tail_returns(self.body, next));
                // A concrete dependency implementation can delegate to a
                // local trait override. Call that exact override when the
                // receiver is an owned unit struct and the input a text view.
                // The dependency returns the Result unmodified.
                if tail
                    && self.depth == 0
                    && let [receiver, text] = inputs.as_slice()
                    && self.tcx().trait_of_assoc(id).is_some()
                    && matches!(text.ty.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_str())
                    && let ty::Adt(def, params) = *receiver.ty.kind()
                    && params.is_empty()
                    && def.did().is_local()
                    && def.is_struct()
                    && def.non_enum_variant().fields.is_empty()
                    && !def.has_dtor(self.tcx())
                    && let (target, site) = self.lower.resolved(id, nested_args)
                    && target.is_local()
                    && site.is_empty()
                    && let key = Key::original(target)
                    && let Some(f) = self.lower.program.functions.get(&key)
                    && f.todo.is_none()
                    && f.error.is_some()
                    && !f.error_value
                    && f.generics.is_empty()
                    && f.params.len() == 2
                    && f.owned.contains(&0)
                    && !f.owned.contains(&1)
                    && f.effects.mutable.is_empty()
                    && f.caller_context.is_none()
                    && !track_caller(self.tcx(), target)
                    && let Ok(sig) = normalized_signature(self.tcx(), key)
                    && sig.safety().is_safe()
                    && sig.inputs() == [receiver.ty, text.ty]
                    && sig.output() == self.local_ty(destination.local)
                {
                    let result = self.lower.ty(sig.output())?;
                    let call = format!("(try {}(move {}, {}))", f.name, receiver.text, text.text);
                    path.remove(&start);
                    return Ok(MirValue {
                        text: self.lower.normalize_capture(call, result)?,
                        ty: sig.output(),
                        shape: MirShape::LocalTail(key),
                    });
                }
                if let [input] = inputs.as_slice()
                    && matches!(input.shape, MirShape::FormattedText)
                    && input.ty.ty_adt_def().is_some_and(|def| {
                        self.tcx().is_lang_item(def.did(), LangItem::String)
                    })
                    && id.is_local()
                    && tail
                    && let key = Key::original(id)
                    && let Some(function) = self.lower.program.functions.get(&key)
                    && function.generics.is_empty()
                    && function.output_constructor.is_none()
                    && function.variant_output.is_none()
                    && self.tcx().fn_sig(id).skip_binder().safety().is_safe()
                    && function.params.len() == 1
                    && function.owned.contains(&0)
                    && function.error.is_none()
                    && function.todo.is_none()
                {
                    path.remove(&start);
                    return Ok(MirValue {
                        text: format!("{}(move {})", function.name, input.text),
                        ty: self.local_ty(destination.local),
                        shape: MirShape::LocalTail(key),
                    });
                }
                let mut checked_call = false;
                let mut result = if let [input] = inputs.as_slice()
                    && let MirShape::FixedSlice(width) = input.shape
                    && self.lower.inherent_slice_method(id, &["as_ptr"])
                    && let ty::Slice(element) = *input.ty.peel_refs().kind()
                    && !element.is_str()
                    && self.tcx().type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx(), self.lower.id),
                        element,
                    )
                    && matches!(self.local_ty(destination.local).kind(),
                        ty::RawPtr(inner, hir::Mutability::Not) if *inner == element)
                {
                    // Alignment is only a conservative fact for address folding.
                    // A generic element still has alignment at least one; the
                    // transparent dereference proof itself uses repr equality,
                    // not a numeric layout fact.
                    let align = self
                        .tcx()
                        .layout_of(ty::TypingEnv::fully_monomorphized().as_query_input(element))
                        .map(|layout| layout.align.abi.bytes())
                        .unwrap_or(1);
                    MirValue {
                        ty: self.local_ty(destination.local),
                        text: input.text.clone(),
                        shape: MirShape::SliceAddress { element, width, align },
                    }
                } else if inputs.len() == 1
                    && matches!(
                        inputs[0].shape,
                        MirShape::FormattedText | MirShape::FormatArgumentsText
                    )
                    && self.tcx().item_name(id).as_str() == "to_string"
                    && self.tcx().trait_of_assoc(id).is_some_and(|owner| {
                        matches!(
                            self.tcx().def_path_str(owner).as_str(),
                            "alloc::string::ToString" | "std::string::ToString"
                        )
                    })
                {
                    // FormattedText is already the exact output of the receiver's
                    // Display implementation, so the standard ToString conversion
                    // is an identity on the materialized UTF-8 text.
                    let text = if matches!(inputs[0].shape, MirShape::FormatArgumentsText) {
                        format!("(({}).text).clone()", inputs[0].text)
                    } else {
                        inputs[0].text.clone()
                    };
                    MirValue {
                        text,
                        ty: self.local_ty(destination.local),
                        shape: MirShape::FormattedText,
                    }
                } else if target.is_none() {
                    let raw_sig = self.tcx().fn_sig(id).instantiate(self.tcx(), nested_args);
                    let sig = self
                        .tcx()
                        .instantiate_bound_regions_with_erased(raw_sig.skip_normalization());
                    let panic_entry = [
                        rustc_span::sym::panic_fmt,
                        rustc_span::sym::panic_display,
                        rustc_span::sym::panic_bounds_check,
                        rustc_span::sym::panic_nounwind,
                        rustc_span::sym::panic_cannot_unwind,
                        rustc_span::sym::panic_misaligned_pointer_dereference,
                        rustc_span::sym::panic_null_pointer_dereference,
                        rustc_span::sym::panic_null_reference_constructed,
                    ]
                    .iter()
                    .any(|sym| self.tcx().is_diagnostic_item(*sym, id));
                    if !(panic_entry && sig.output().is_never()) {
                        return Err("mir diverging dependency call".into());
                    }
                    path.remove(&start);
                    return Ok(self.diverging(self.local_ty(destination.local)));
                } else if matches!(self.tcx().crate_name(id.krate).as_str(), "core" | "std")
                    && self.tcx().def_path_str(id).contains("fmt::rt::Argument")
                    && matches!(self.tcx().item_name(id).as_str(), "new_display" | "new_debug")
                    && inputs.len() == 1
                {
                    let input = inputs[0].clone();
                    let debug = self.tcx().item_name(id).as_str() == "new_debug";
                    MirValue {
                        text: input.text.clone(),
                        ty: self.local_ty(destination.local),
                        shape: if debug {
                            MirShape::FormatArgumentDebug(Box::new(input))
                        } else {
                            MirShape::FormatArgument(Box::new(input))
                        },
                    }
                } else if matches!(self.tcx().crate_name(id.krate).as_str(), "core" | "std")
                    && self.tcx().def_path_str(id).contains("fmt::Arguments")
                    && self.tcx().item_name(id).as_str() == "new"
                    && inputs.len() == 2
                {
                    self.mir_format_arguments(
                        &inputs[0],
                        &inputs[1],
                        destination.local.as_usize(),
                    )?
                } else if self.tcx().is_intrinsic(id, sym::saturating_sub) {
                    self.machine_call(id, nested_args, inputs, self.local_ty(destination.local), &[])?
                } else if self.tcx().intrinsic(id).is_some() {
                    if self
                        .tcx()
                        .intrinsic(id)
                        .is_some_and(|intrinsic| intrinsic.name.as_str() == "cold_path")
                    {
                        self.value("()".into(), self.tcx().types.unit)
                    } else {
                        return Err("mir intrinsic".into());
                    }
                } else if inputs.is_empty()
                    && let Some(operation) = self.nullary_trait_operation(
                        id,
                        nested_args,
                        self.local_ty(destination.local),
                    )?
                {
                    operation
                } else if inputs.len() == 2
                    && crate::program::repeated_vec_element(
                        self.tcx(), id, self.place_ty(*destination),
                    ) == Some(inputs[0].ty)
                {
                    self.repeated_vec(&inputs, self.place_ty(*destination))?
                } else if self.standard_slice_constructor(
                    id,
                    &inputs,
                    self.local_ty(destination.local),
                ) {
                    self.machine_call(
                        id,
                        nested_args,
                        inputs,
                        self.local_ty(destination.local),
                        &[],
                    )?
                } else if self.lower.inherent_slice_method(id, &["get_unchecked"]) {
                    let [source, _] = inputs.as_slice() else {
                        return Err("mir unchecked slice arguments".into());
                    };
                    if !matches!(source.ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                        || !matches!(self.normalize_ty(source.ty.peel_refs()).kind(),
                            ty::Slice(t) if self.lower.program.types.is_copy(*t)
                                && !self.lower.program.types.borrowed(*t)
                                && self.lower.program.types.blood(*t).is_ok())
                    {
                        return Err("mir unchecked slice source".into());
                    }
                    checked_call = true;
                    self.checked_slice_range(&inputs, destination.local.as_usize())?
                        .ok_or("mir unchecked slice range")?
                } else if let Some(indexed) = self.mir_slice_index(
                    id,
                    &inputs,
                    destination.local.as_usize(),
                )? {
                    checked_call = true;
                    indexed
                } else if let Some(operation) = self.mir_trait_operation(
                    id,
                    nested_args,
                    &inputs,
                    self.local_ty(destination.local),
                )? {
                    operation
                } else if matches!(
                    self.tcx().crate_name(id.krate).as_str(),
                    "alloc" | "core" | "std"
                ) && (matches!(
                    self.tcx().item_name(id).as_str(),
                    "get"
                        | "index"
                        | "len"
                        | "is_empty"
                        | "copied"
                        | "map"
                        | "checked_add"
                        | "checked_sub"
                        | "checked_mul"
                ) || self.tcx().is_lang_item(id, LangItem::TryTraitBranch)
                    || self.tcx().is_lang_item(id, LangItem::TryTraitFromResidual))
                {
                    let length_source = if self.lower.inherent_slice_method(id, &["len"])
                        && let [argument] = args.as_ref()
                    {
                        self.operand_shared_slice_source(&argument.node)
                    } else {
                        None
                    };
                    let mut value = self.machine_call(id, nested_args, inputs, self.local_ty(destination.local), &[])?;
                    if let Some(source) = length_source {
                        value.shape = MirShape::SliceLen {
                            source,
                            frame: self.frame,
                        };
                    }
                    value
                } else if let Some(value) = self.transparent_handle_deref(
                    id,
                    nested_args,
                    &inputs,
                    self.local_ty(destination.local),
                ) {
                    value
                } else {
                    let (resolved, resolved_args) = self.lower.resolved(id, nested_args);
                    // A resolved Fn* method can be a closure. Its signature
                    // lives in the closure args and is invalid for fn_sig.
                    if !matches!(self.tcx().def_kind(resolved),
                        hir::def::DefKind::Fn | hir::def::DefKind::AssocFn | hir::def::DefKind::Ctor(..))
                        || !self.tcx().is_mir_available(resolved)
                        || self.tcx().intrinsic(resolved).is_some()
                        || self
                            .tcx()
                            .fn_sig(resolved)
                            .skip_binder()
                            .safety()
                            .is_unsafe()
                        || self.depth >= 7
                    {
                        return Err(format!("mir call {}", self.tcx().def_path_str(resolved)));
                    }
                    if let Some(indexed) = self.mir_slice_index(
                        resolved,
                        &inputs,
                        destination.local.as_usize(),
                    )? {
                        checked_call = true;
                        indexed
                    } else {
                    let resolved_name = self.tcx().def_path_str(resolved);
                    let body = self.tcx().optimized_mir(resolved);
                    let nested_fmt_tail = self.fmt_tail
                        && inputs.len() == 2
                        && inputs[1].text == "()"
                        && self.fmt_protocol_shape(resolved);
                    let mut nested = MirInline {
                        lower: self.lower,
                        body,
                        args: resolved_args,
                        depth: self.depth + 1,
                        frame: MirInline::next_frame(),
                        aliases: std::cell::RefCell::new(HashMap::new()),
                        alias_shapes: std::cell::RefCell::new(HashMap::new()),
                        closures: std::cell::RefCell::new(HashMap::new()),
                        closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
                        machine: false,
                        has_bounds_check: false,
                        enum_constraints: Vec::new(),
                        fmt_tail: nested_fmt_tail,
                        mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
                    };
                    let mut nested_env = HashMap::new();
                    for (index, input) in inputs.into_iter().enumerate() {
                        nested_env.insert(mir::Local::from_usize(index + 1), input);
                    }
                    let mut nested_gas = 160;
                    let mut nested_path = HashSet::new();
                    let mut value = nested.eval_block(
                        mir::BasicBlock::ZERO,
                        nested_env,
                        &mut nested_gas,
                        &mut nested_path,
                    ).map_err(|error| {
                        format!("{} in {}", error, resolved_name)
                    })?;
                    let nested_checked_call = nested.has_bounds_check;
                    drop(nested);
                    if let MirShape::LocalTail(key) = value.shape {
                        if tail {
                            path.remove(&start);
                            return Ok(value);
                        }
                        // A pure consumer is exact at its single MIR use: move
                        // checking prevents duplication, and there are no effects
                        // whose order would be erased. Fallible or effectful
                        // consumers still have to remain the tail value.
                        let function = &self.lower.program.functions[&key];
                        if function.error.is_some()
                            || !function.effects.mutable.is_empty()
                            || !function.effects.needs.is_empty()
                            || !function.effects.fails.is_empty()
                        {
                            return Err("mir non-tail local consumer".into());
                        }
                        self.lower.calls.push(crate::program::Call {
                            target: key,
                            handles_error: false,
                            origins: vec![None; function.params.len()],
                        });
                        value.shape = MirShape::Plain;
                    }
                    checked_call = nested_checked_call;
                    value
                    }
                };
                if !destination.projection.is_empty() {
                    return Err("mir call destination".into());
                }
                let next = target.ok_or("mir diverging call")?;
                // A nested bounds check can panic even if the caller discards
                // the return value. Evaluate it once, before the continuation.
                let binding = if checked_call {
                    let typing_env = ty::TypingEnv::post_analysis(self.tcx(), self.lower.id);
                    if result.ty.needs_drop(self.tcx(), typing_env) {
                        return Err(format!("mir checked call drop result {}", result.ty));
                    }
                    self.has_bounds_check = true;
                    let name = self.lower.unique_local(format!(
                        "baChecked{}_{}",
                        self.depth,
                        start.as_u32()
                    ));
                    let text = std::mem::replace(&mut result.text, name.clone());
                    result = Self::rebound_shape(&result, &name)?;
                    Some(format!("let {name} = {text}"))
                } else {
                    None
                };
                env.insert(destination.local, result);
                let mut out = self.eval_block(next, env, gas, path)?;
                path.remove(&start);
                if let Some(binding) = binding {
                    // The binding is sequenced before whatever continuation
                    // shape follows; it does not duplicate or reshape that
                    // continuation, so composite results are exact here.
                    out.text = block(&[binding, out.text]);
                }
                Ok(out)
            }
            _ => {
                path.remove(&start);
                Err("mir terminator".into())
            }
        }
    }
}

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    // Zero construction for a machine-initialised local: exact bits with no
    // semantic content, because MIR paths always assign before reading.
    fn machine_zero(&mut self, ty: Ty<'tcx>) -> Result<String, String> {
        if let Some((inner, _, _)) = self.flatten_option(ty) {
            return self.machine_zero(inner);
        }
        if self.lower.program.types.slice_iter_element(ty).is_some() {
            return Ok("([], (0u64, 0u64))".into());
        }
        if let Some(inner) = self.lower.program.types.enumerate_inner(ty) {
            let zero = self.machine_zero(inner)?;
            let rendered = self.lower.ty(ty)?;
            return Ok(format!("{rendered} {{ iter: {zero}, count: 0u64 }}"));
        }
        if self.control_flow_option_output(ty).is_some() {
            let rendered = self.machine_local_type(ty)?;
            return Ok(format!("{rendered}.None"));
        }
        if self.lower.mir_partial_view_mirror(ty) {
            let payload = if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
                *inner
            } else {
                self.lower.program.types.shared_handle_target(ty).unwrap_or(ty)
            };
            let ty::Adt(def, args) = payload.kind() else {
                return Err(format!("machine zero view {ty}"));
            };
            if !def.is_struct() {
                return Err(format!("machine zero view {ty}"));
            }
            let view = self
                .lower
                .program
                .types
                .views
                .get(&def.did())
                .ok_or_else(|| format!("machine zero view {ty}"))?;
            let mut fields = Vec::new();
            for field in def.all_fields() {
                if !view.fields.contains_key(&field.name) {
                    continue;
                }
                let field_ty = self.instantiate_ty(field.ty(self.tcx(), args).skip_normalization());
                let zero = self.machine_zero(field_ty)?;
                fields.push(format!("{}: {zero}", crate::types::ident(field.name)));
            }
            let rendered = self
                .lower
                .mir_machine_type(ty)
                .map_err(|error| format!("machine zero view {ty}: {error}"))?;
            return Ok(format!("{rendered} {{ {} }}", fields.join(", ")));
        }

        // Shared slice/str views erase to the slice in Blood; the empty slice
        // is the only value that never aliases anything.
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
            if matches!(inner.kind(), ty::Str) {
                return Ok("\"\"".into());
            }
            if matches!(inner.kind(), ty::Slice(_)) {
                return Ok("[]".into());
            }
            // Blood erases shared references: the machine local holds the
            // referent value, so its zero is the referent zero.
            return self.machine_zero(*inner);
        }
        // A never local is unreachable storage: no path reads it, so the unit
        // bits are exact for every observable use.
        if ty.is_never() {
            return Ok("()".into());
        }
        if matches!(ty.kind(), ty::Str) {
            return Ok("\"\"".into());
        }
        if ty.is_unit() {
            return Ok("()".into());
        }
        if matches!(ty.kind(), ty::Bool) {
            return Ok("false".into());
        }
        if let Some(width) = self.lower.scalar_width(ty) {
            let suffix = self.lower.ty(ty)?;
            return self.lower.render_scalar(ty, 0, width, &suffix);
        }
        if let ty::Array(elem, count) = ty.kind() {
            if matches!(count.kind(), ty::ConstKind::Param(_))
                && self.machine_array_element(*elem)
            {
                return Ok("[]".into());
            }
            let zero = self.machine_zero(*elem)?;
            if let Some(n) = count.try_to_target_usize(self.tcx()) {
                let mut parts = Vec::new();
                for _ in 0..n.min(64) {
                    parts.push(zero.clone());
                }
                if n <= 64 {
                    return Ok(format!("[{}]", parts.join(", ")));
                }
            }
            return Err(format!("machine zero array {ty}"));
        }
        if let ty::Tuple(elems) = ty.kind() {
            let mut parts = Vec::new();
            for elem in elems.iter() {
                parts.push(self.machine_zero(elem)?);
            }
            return Ok(mir_tuple_text(&parts));
        }
        if self.lower.program.types.shared_handle_slice(ty) || self.boxed_slice(ty).is_some() {
            return Ok("[]".into());
        }
        if let Some(target) = self.lower.program.types.shared_handle_target(ty)
            && self.lower.program.types.shared_handle_data(ty)
        {
            return self.machine_zero(target);
        }
        if let ty::Adt(def, args) = ty.kind()
            && def.is_box()
            && self.lower.program.types.boxed_value(ty).is_some()
        {
            let inner = args.type_at(0);
            let zero = self.machine_zero(inner)?;
            return Ok(format!("std.Box.new({zero})"));
        }
        if self.lower.program.types.integer_range(ty)
            && let ty::Adt(_, range_args) = ty.kind()
        {
            let zero = self.machine_zero(range_args.type_at(0))?;
            return Ok(format!("({zero}, {zero})"));
        }
        if let ty::Adt(def, args) = ty.kind() {
            if def.is_phantom_data() {
                return Ok("()".into());
            }
            if self.tcx().is_lang_item(def.did(), crate::LangItem::String) {
                return Ok("\"\"".into());
            }
            if Some(def.did()) == crate::types::str_chars_def(self.tcx()) {
                return Ok("(\"\", 0u64)".into());
            }
            if self
                .tcx()
                .is_diagnostic_item(rustc_span::sym::Vec, def.did())
            {
                return Ok("[]".into());
            }
            if self.tcx().is_lang_item(def.did(), crate::LangItem::Option) {
                let rendered = self.lower.ty(ty)?;
                return Ok(format!("{rendered}.None"));
            }
            // Plain data structs have a structural zero: every field its own
            // zero. Anything with invariants (non-zero types, manual Drop) is
            // excluded because the constructor would not be a lie the machine
            // can tell before the first real assignment.
            if def.is_enum() && self.tcx().adt_destructor(def.did()).is_none() {
                // No path reads a machine zero before the first assignment,
                // so any constructible value is exact: use the first variant
                // whose fields all have zeros.
                let rendered = self.lower.ty(ty)?;
                let base = rendered.split('<').next().unwrap_or("").to_string();
                if base.is_empty() {
                    return Err(format!("machine zero {ty}"));
                }
                for variant in def.variants() {
                    let mut fields = Vec::new();
                    let mut possible = true;
                    for (index, field) in variant.fields.iter().enumerate() {
                        let field_ty =
                            self.normalize_ty(field.ty(self.tcx(), args).skip_normalization());
                        match self.machine_zero(field_ty) {
                            Ok(zero) => {
                                let name = if field
                                    .name
                                    .as_str()
                                    .chars()
                                    .next()
                                    .is_some_and(|c| c.is_ascii_digit())
                                {
                                    format!("field{index}")
                                } else {
                                    ident(field.name)
                                };
                                fields.push(format!("{name}: {zero}"));
                            }
                            Err(_) => {
                                possible = false;
                                break;
                            }
                        }
                    }
                    if possible {
                        let variant_name = ident(variant.name);
                        if fields.is_empty() {
                            return Ok(format!("{}.{variant_name}", Self::constructor_path(&base)));
                        }
                        return Ok(format!(
                            "{}.{variant_name} {{ {} }}",
                            Self::constructor_path(&base),
                            fields.join(", ")
                        ));
                    }
                }
                return Err(format!("machine zero enum {ty}"));
            }
            if def.is_struct() && self.tcx().adt_destructor(def.did()).is_none() {
                let rendered = self.lower.ty(ty)?;
                if rendered.is_empty() {
                    return Err(format!("machine zero {ty}"));
                }
                let rendered = rendered.split('<').next().unwrap_or("").to_string();
                if rendered.is_empty() {
                    return Err(format!("machine zero {ty}"));
                }
                let variant = def.non_enum_variant();
                let mut fields = Vec::new();
                for (index, field) in variant.fields.iter().enumerate() {
                    let field_ty =
                        self.normalize_ty(field.ty(self.tcx(), args).skip_normalization());
                    let zero = self.machine_zero(field_ty)?;
                    let name = if field
                        .name
                        .as_str()
                        .chars()
                        .next()
                        .is_some_and(|c| c.is_ascii_digit())
                    {
                        format!("field{index}")
                    } else {
                        ident(field.name)
                    };
                    fields.push(format!("{name}: {zero}"));
                }
                return Ok(format!("{rendered} {{ {} }}", fields.join(", ")));
            }
        }
        Err(format!("machine zero {ty}"))
    }

    fn machine_local_type(&mut self, ty: Ty<'tcx>) -> Result<String, String> {
        if let Some((inner, _, _)) = self.flatten_option(ty) {
            return self.machine_local_type(inner);
        }
        if let ty::Adt(def, _) = ty.kind()
            && self.tcx().is_lang_item(def.did(), crate::LangItem::String)
        {
            return Ok("str".into());
        }
        if let ty::Adt(def, _) = ty.kind()
            && Some(def.did()) == crate::types::str_chars_def(self.tcx())
        {
            return Ok("(str, u64)".into());
        }
        if let ty::Adt(def, args) = ty.kind()
            && self
                .tcx()
                .is_diagnostic_item(rustc_span::sym::Vec, def.did())
            && self.lower.program.types.global_allocator(args)
        {
            let element = self.machine_local_type(args.type_at(0))?;
            return Ok(format!("Vec<{element}>"));
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
            if inner.is_str() {
                return Ok("str".into());
            }
            if inner.is_slice() {
                // A borrowed slice remains a view on entry, even when
                // references inside owned aggregates use snapshots.
                return self.lower.ty(ty);
            }
            return self.machine_local_type(*inner);
        }
        if let Some(output) = self.control_flow_option_output(ty) {
            let output = self.machine_local_type(output)?;
            return Ok(format!("Option<{output}>"));
        }
        let has_shared_ref = ty.walk().any(|part| {
            part.as_type()
                .is_some_and(|part| matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Not)))
        });
        if has_shared_ref
            && !ty.walk().any(|part| {
                part.as_type()
                    .is_some_and(|part| matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
            })
            && self.lower.program.types.cloneable_data(ty)
        {
            return self.lower.program.types.snapshot_type(ty);
        }
        if ty.is_never() {
            return Ok("()".into());
        }
        self.lower
            .mir_machine_type(ty)
            .map_err(|error| format!("machine type {ty}: {error}"))
    }

    // The write target of a MIR place as assignable Blood text.
    fn machine_mut_view_write(
        &mut self,
        dest: mir::Place<'tcx>,
        value: &MirValue<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        if dest.projection.as_slice() != [mir::PlaceElem::Deref] {
            return Ok(false);
        }
        let (base, shape) = if let Some(input) = env.get(&dest.local) {
            (input.text.clone(), input.shape.clone())
        } else if let Some(target) = self.aliases.borrow().get(&dest.local) {
            (
                target.clone(),
                self.alias_shapes
                    .borrow()
                    .get(&dest.local)
                    .cloned()
                    .unwrap_or(MirShape::MutablePlace),
            )
        } else {
            return Ok(false);
        };
        let MirShape::MutSliceAddress { element, start, end, projection, .. } = shape else {
            return Ok(false);
        };
        let wrapper = self.place_ty(dest);
        if wrapper != value.ty {
            return Err("machine mutable view write type".into());
        }
        if let Some(witness) = projection {
            if !matches!(wrapper.kind(), ty::Param(_)) {
                return Err("machine projected write type".into());
            }
            lines.push(format!("{witness}.put(mut {base}, {start}, {end}, move {})", value.text));
            return Ok(true);
        }
        let layout = super::transparent::transparent_array(self.tcx(), wrapper)
            .filter(|layout| layout.element == element)
            .filter(|layout| self.lower.program.types.is_copy(layout.wrapper))
            .ok_or("machine mutable view write layout")?;
        let rendered = self
            .machine_local_type(wrapper)
            .map_err(|_| "machine mutable view write type".to_string())?;
        let held = format!("baMutView{}", lines.len());
        lines.push(format!("let {held}: {rendered} = {}", value.text));
        // The view constructor already proved this equality at its original
        // program point. Repeating the cheap bounds fact here keeps the
        // indexed writes within the proven backing range even when the view
        // came through the unchecked unsafe contract.
        lines.push(format!("assert ({end} - {start}) == {}u64", layout.width));
        for index in 0..layout.width {
            let at = if index == 0 {
                start.clone()
            } else {
                format!("({start} + {index}u64)")
            };
            lines.push(format!(
                "{base}[{at}] = {held}.{}[{index}]",
                ident(layout.field)
            ));
        }
        Ok(true)
    }

    fn machine_place_target_shape(
        &mut self,
        place: mir::Place<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<(String, MirShape<'tcx>), String> {
        // Writes through a projection of an Option-wrapped parametric slot
        // have no proven meaning: the payload is opaque, so neither field
        // nor deref paths can target inside it.
        if !place.projection.is_empty() && self.option_wrapped.borrow().contains(&place.local) {
            return Err("machine projected option slot write".into());
        }
        if let [mir::PlaceElem::Deref] = place.projection.as_slice() {
            let mut base = if let Some(target) = self.aliases.borrow().get(&place.local) {
                MirValue {
                    text: target.clone(),
                    ty: self.instantiate_ty(self.body.local_decls[place.local].ty),
                    shape: self
                        .alias_shapes
                        .borrow()
                        .get(&place.local)
                        .cloned()
                        .unwrap_or(MirShape::MutablePlace),
                }
            } else {
                env.get(&place.local)
                    .cloned()
                    .ok_or_else(|| format!("uninitialized mir local _{}", place.local.as_usize()))?
            };
            if let MirShape::MutSliceAddress { element, start, end, .. } = &mut base.shape
                && let ty::RawPtr(pointee, hir::Mutability::Mut) = *base.ty.kind()
            {
                let layout = super::transparent::transparent_array(self.tcx(), pointee)
                    .filter(|layout| layout.element == *element)
                    .ok_or("mir mutable slice wrapper layout")?;
                // A thin pointer addresses the first wrapper, even when the
                // backing slice is longer. The pointee fixes the loan's extent.
                *end = format!("({start} + {}u64)", layout.width);
                return Ok((base.text, base.shape));
            }
        }
        Ok((self.machine_place_target(place, env)?, MirShape::MutablePlace))
    }

    // A write to an Option-wrapped parametric local stores the payload.
    fn wrap_option_write(&self, local: mir::Local, text: &str) -> String {
        if self.option_wrapped.borrow().contains(&local) {
            format!("Option.Some({text})")
        } else {
            text.to_string()
        }
    }

    // A read of an Option-wrapped parametric local unwraps the payload.
    // Valid MIR never reads the local before its first write, so the empty
    // case is unreachable; the diverging arm never executes.
    fn wrap_option_read(&self, local: mir::Local, text: &str) -> String {
        if self.option_wrapped.borrow().contains(&local) {
            format!("(match {text} {{ Option.Some(baOvw) => baOvw, Option.None => assert false }})")
        } else {
            text.to_string()
        }
    }

    fn machine_place_target(
        &mut self,
        place: mir::Place<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<String, String> {
        let base = if let Some(target) = self.aliases.borrow().get(&place.local) {
            MirValue {
                text: target.clone(),
                ty: self.instantiate_ty(self.body.local_decls[place.local].ty),
                shape: self
                    .alias_shapes
                    .borrow()
                    .get(&place.local)
                    .cloned()
                    .unwrap_or(MirShape::Plain),
            }
        } else {
            env.get(&place.local)
                .cloned()
                .ok_or_else(|| format!("uninitialized mir local _{}", place.local.as_usize()))?
        };
        if let [mir::PlaceElem::Deref, mir::PlaceElem::Field(field, field_ty)] =
            place.projection.as_slice()
            && let ty::Ref(_, inner, hir::Mutability::Mut) = base.ty.kind()
            && matches!(inner.kind(), ty::Closure(..))
            && let MirShape::Adt { fields, .. } = &base.shape
            && let Some(capture) = fields.get(field.as_usize())
            && matches!(capture.shape, MirShape::ScalarCapture)
            && capture.ty == self.instantiate_ty(*field_ty)
        {
            return Ok(capture.text.clone());
        }
        let mut text = base.text;
        let mut ty = base.ty;
        let mut shape = base.shape.clone();
        if text.is_empty()
            && !place.projection.is_empty()
            && !matches!(shape, MirShape::Adt { .. } | MirShape::Tuple(_))
        {
            return Err("machine write through virtual base".into());
        }
        for elem in place.projection {
            // A field of a decomposed virtual adapter is a real machine
            // local: writes route to it by name instead of projecting off a
            // value that has no text of its own.
            if let mir::PlaceElem::Field(field, field_ty) = elem {
                let routed = match &shape {
                    MirShape::Adt { fields, .. } => fields.get(field.as_usize()),
                    MirShape::Tuple(fields) => fields.get(field.as_usize()),
                    _ => None,
                };
                if let Some(field_value) = routed
                    && !field_value.text.is_empty()
                {
                    text = field_value.text.clone();
                    ty = self.instantiate(field_ty);
                    shape = field_value.shape.clone();
                    continue;
                }
            }
            match elem {
                mir::PlaceElem::Deref => {
                    if let ty::Ref(_, inner, hir::Mutability::Mut) = ty.kind() {
                        ty = *inner;
                    } else {
                        return Err("machine place write dereference".into());
                    }
                }
                mir::PlaceElem::Field(field, field_ty) => {
                    if text.is_empty() {
                        return Err("machine write through virtual base".into());
                    }
                    let access = match ty.kind() {
                        ty::Tuple(_) => format!("{text}.{}", field.as_usize()),
                        ty::Adt(def, _) => {
                            let variant = def.non_enum_variant();
                            if let Some(included) = self
                                .partial_view_field_inclusion(ty, rustc_abi::VariantIdx::ZERO)
                                && !included.get(field.as_usize()).copied().unwrap_or(false)
                            {
                                return Err("machine unrepresented partial field write".into());
                            }
                            let Some(field_def) = variant.fields.get(field) else {
                                return Err("machine field write".into());
                            };
                            format!("{text}.{}", ident(field_def.name))
                        }
                        _ => return Err("machine projection write".into()),
                    };
                    text = access;
                    ty = self.instantiate(field_ty);
                    shape = MirShape::Plain;
                }
                mir::PlaceElem::Index(local) => {
                    if text.is_empty() {
                        return Err("machine write through virtual base".into());
                    }
                    let Some(index) = env.get(&local) else {
                        return Err("machine index write".into());
                    };
                    text = format!("{text}[{}]", index.text);
                    ty = match ty.kind() {
                        ty::Slice(elem) | ty::Array(elem, _) => *elem,
                        ty::Adt(def, args)
                            if self
                                .tcx()
                                .is_diagnostic_item(rustc_span::sym::Vec, def.did()) =>
                        {
                            args.type_at(0)
                        }
                        _ => return Err("machine index base".into()),
                    };
                }
                _ => return Err("machine place write projection".into()),
            }
        }
        Ok(text)
    }

    // A whole MIR body as a state machine: one step per basic block inside a
    // single loop, with the result in a dedicated variable. Handles cycles,
    // so loops of the original program become machine iterations. Panics and
    // assertions trap through Blood `assert`, like Rust; unwinding does not
    // exist, so cleanup edges are dropped exactly as they would be on a trap.
    fn eval_machine(&mut self, inputs: Vec<MirValue<'tcx>>) -> Result<String, String> {
        self.eval_machine_hoisted(inputs, &[])
    }

    fn eval_machine_hoisted(
        &mut self,
        inputs: Vec<MirValue<'tcx>>,
        hoist: &[bool],
    ) -> Result<String, String> {
        let mut env: HashMap<mir::Local, MirValue<'tcx>> = HashMap::new();
        let mut declarations = Vec::new();
        for (index, input) in inputs.into_iter().enumerate() {
            let local = mir::Local::from_usize(index + 1);
            // A hoisted affine input aliases the caller's slot directly:
            // the source is never reassigned, MIR kills it at the move,
            // and no binding is emitted at all — so there is no move for
            // the dispatch loop to repeat. The consumption is exactly the
            // one MIR proves.
            if hoist.get(index).copied().unwrap_or(false)
                && !input.text.is_empty()
                && matches!(input.shape, MirShape::Plain)
            {
                self.affine_aliases.borrow_mut().insert(local);
                env.insert(local, input);
                continue;
            }
            if let MirShape::Closure(id, closure_args, captures) = &input.shape {
                // A closure carried through a reborrow crosses the machine
                // boundary as the same virtual callable — even when its
                // type is the mutable reference the reborrow produced.
                let entry = (*id, *closure_args, captures.clone());
                self.closures.borrow_mut().insert(local, entry);
                continue;
            }
            if matches!(input.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                // A borrow of a decomposed virtual adapter arrives empty of
                // text but carrying the referent's structural shape: the
                // state lives in the outer machine's field locals, and the
                // shape routes reads and writes to them exactly as inside
                // one machine. Materializing the reference itself still
                // fails at the use site.
                let structural = input.text.is_empty()
                    && matches!(input.shape, MirShape::Adt { .. } | MirShape::Tuple(_));
                if !structural
                    && !matches!(input.shape, MirShape::MutablePlace | MirShape::MutSliceAddress { .. })
                {
                    return Err("machine mutable input is not a stable place".into());
                }
                self.aliases
                    .borrow_mut()
                    .insert(local, input.text.clone());
                self.alias_shapes
                    .borrow_mut()
                    .insert(local, input.shape.clone());
                continue;
            }
            if let MirShape::Closure(id, closure_args, captures) = input.shape {
                self.closures
                    .borrow_mut()
                    .insert(local, (id, closure_args, captures));
                continue;
            }
            // A callable parameter is second-class exactly like a closure:
            // it crosses the boundary as the same virtual value and only
            // the invocation path may consume it.
            if matches!(input.shape, MirShape::CallableParam(..)) {
                env.insert(local, input);
                continue;
            }
            // A virtual input (closure-bearing adapter) crosses the machine
            // boundary as a shape only: it is seeded into the environment
            // without any declaration, exactly as the virtual write path
            // keeps it inside one machine. Any materializing use fails at
            // the use site rather than emitting empty text.
            if input.text.is_empty()
                && matches!(input.shape, MirShape::Adt { .. } | MirShape::Tuple(_))
            {
                env.insert(local, input);
                continue;
            }
            let name = format!("baMa{}x{}", self.depth, local.as_usize());
            let rendered = self.machine_local_type(input.ty)?;
            // By-value inputs owned by the callee are moved, not duplicated:
            // MIR consumption is affine-linear by construction, so the
            // caller's value cannot be observed after the call. Duplicating
            // affine values (iterators, adapters) is both impossible and
            // semantically wrong — a clone would not be the consumed value.
            let input_text = if matches!(input.ty.kind(), ty::Ref(..)) {
                self.machine_duplicated_text(&input)?
            } else {
                input.text.clone()
            };
            // A nested machine evaluates inside an arm of the outer
            // dispatch loop: binding a non-Copy input here moves the
            // caller's slot inside that loop, which Blood reads as a
            // potential re-move no matter what MIR proves about single
            // execution. Hoisting eliminates the binding for plain
            // invariant slots; anything still needing a move — constructed
            // inputs like adapter literals capture-move their fields — is
            // refused rather than emitted invalid. References are
            // provenance, Copy inputs duplicate, and top-level machines
            // re-evaluate per real call, so none of them falls under this.
            if self.depth >= 1
                && !matches!(input.ty.kind(), ty::Ref(..))
                && !input.ty.is_unit()
                // Closure and callable shapes never materialize as Blood
                // values: the machine inlines every call, and the only
                // closure types reaching the machine carry zero-sized
                // drop-inert captures by construction, so there is no
                // affine slot whose re-move inside the loop could be
                // observed.
                && !matches!(input.shape, MirShape::Closure(..) | MirShape::CallableParam(..))
                && !self.lower.program.types.is_copy(input.ty)
                && !self.machine_erased_copy(input.ty, 0)
            {
                // A composite input text — an adapter construction moving
                // its fields inline — hides moves the hoist scan never
                // sees, and the sound-context chain does not cover them:
                // the construction may sit in a later arm even when the
                // machine itself is seeded in the prelude. Only simple
                // slot texts in a proven sound context may bind.
                let simple_slot = !input_text.is_empty()
                    && input_text.chars().all(|c| c.is_alphanumeric() || c == '_');
                if !(self.machine_emitted_sound && simple_slot) {
                    return Err("machine nested affine input inside dispatch loop".into());
                }
            }
            declarations.push(format!("let {name}: {rendered} = {input_text}"));
            env.insert(
                local,
                MirValue {
                    text: name,
                    ty: input.ty,
                    shape: Self::copy_scalar_shape(&input.shape),
                },
            );
        }
        self.eval_machine_seeded(env, declarations, None)
    }

    // The machine loop over a pre-seeded environment. Closure evaluation uses
    // this with the capture environment as a shape-only first local, which
    // has no Blood type and therefore no declaration.
    fn eval_machine_seeded(
        &mut self,
        mut env: HashMap<mir::Local, MirValue<'tcx>>,
        mut declarations: Vec<String>,
        cells: Option<&cells::Cells<'tcx>>,
    ) -> Result<String, String> {
        if self.body.basic_blocks.len() > 220 {
            return Err("machine expansion limit".into());
        }
        let machine_return = self.instantiate_ty(self.body.return_ty());
        let machine_return_data = match machine_return.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => *inner,
            _ => machine_return,
        };
        // Machine locals model repeated writes. They do not carry the
        // structured evaluator's proof for an individual partial owner.
        if self.lower.program.types.is_partial_view(machine_return)
            && machine_return.needs_drop(self.tcx(), ty::TypingEnv::post_analysis(self.tcx(), self.lower.id))
        {
            return Err("machine partial return with unknown drop state".into());
        }
        let mutable_ref_return = matches!(machine_return.kind(), ty::Ref(_, _, hir::Mutability::Mut));
        if !mutable_ref_return
            && (self.machine_zero(machine_return).is_err()
                || self.machine_local_type(machine_return).is_err()
                || (!self.lower.program.types.is_copy(machine_return_data)
                    && !machine_return_data.is_unit()
                    && !self.lower.program.types.cloneable_data(machine_return_data)
                    && !self.lower.mir_partial_view_mirror(machine_return_data)))
        {
            return Err("machine return type".into());
        }
        for local in self.body.local_decls.iter() {
            let ty = self.instantiate_ty(local.ty);
            if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                continue;
            }
        }
        let metadata_sources = self.slice_metadata_sources();
        for local in self.body.local_decls.indices() {
            if env.contains_key(&local) || metadata_sources.contains_key(&local) {
                continue;
            }
            let ty = self.instantiate_ty(self.body.local_decls[local].ty);
            // Mutable borrows are never materialised: they live in the alias
            // table and any value use is rejected later. Closures likewise
            // live in the closure table.
            if matches!(ty.kind(), ty::RawPtr(..))
                || matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                || matches!(ty.kind(), ty::Closure(..))
            {
                continue;
            }
            let zero_result = self.machine_zero(ty);
            let rendered_result = self.machine_local_type(ty);
            let (zero, rendered, wrapped) = match (&zero_result, &rendered_result) {
                (Ok(zero), Ok(rendered)) => (zero.clone(), rendered.clone(), false),
                (Err(_), Ok(rendered))
                    if ty.has_non_region_param() && self.machine_erased_copy(ty, 0) =>
                {
                    ("Option.None".to_string(), format!("Option<{rendered}>"), true)
                }
                _ => continue,
            };
            let name = format!("baMa{}x{}", self.depth, local.as_usize());
            if wrapped {
                self.option_wrapped.borrow_mut().insert(local);
            }
            // Blood requires an owned initial value when a machine result
            // containing a slice is reassigned inside the dispatch loop.
            let zero = if let ty::Adt(def, args) = ty.peel_refs().kind()
                && def.is_struct()
                && def.all_fields().any(|f| {
                    crate::types::shared_slice(f.ty(self.tcx(), args).skip_normalization())
                })
                && self.lower.program.types.snapshot_cloneable_data(ty)
                && !self.lower.program.types.handwritten_clone_data(ty)
            {
                format!("({zero}).clone()")
            } else {
                zero
            };
            declarations.push(format!("let {name}: {rendered} = {zero}"));
            env.insert(
                local,
                MirValue {
                    text: name,
                    ty,
                    shape: if self.control_flow_option_output(ty).is_some() {
                        MirShape::ControlFlowOption
                    } else {
                        MirShape::Plain
                    },
                },
            );
        }
        // Virtual adapter constructions decompose their materializable fields
        // into real machine locals: adapter state mutates during consumption
        // (the enumerate count is the canonical case) and only a real local
        // can be reassigned across machine iterations. The scan is static —
        // keyed by the construction destination, which the hook verifies is
        // assigned exactly once — so the slots line up with the runtime
        // construction sites one to one. Fields that stay virtual at runtime
        // simply leave their slot unused at its zero value.
        let mut decomposition: HashMap<mir::Local, Vec<Option<(String, String, String)>>> =
            HashMap::new();
        // Slots born with the real value at preamble time: the construction
        // arm must not move the input a second time, or the Blood move would
        // read a dead local. Keyed by destination local, then field index.
        let mut hoisted_slots: HashMap<mir::Local, HashSet<usize>> = HashMap::new();
        for (scan_bb_index, scan_data) in self.body.basic_blocks.iter_enumerated() {
            let mir::TerminatorKind::Call {
                func,
                args: scan_args,
                destination: scan_dest,
                ..
            } = &scan_data.terminator().kind
            else {
                continue;
            };
            if !scan_dest.projection.is_empty() || self.assignments(scan_dest.local) != 1 {
                continue;
            }
            let scan_func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
            let ty::FnDef(scan_id, _) = *scan_func_ty.kind() else {
                continue;
            };
            let Some(scan_shape) = Self::constructor_shape(self.tcx(), scan_id) else {
                continue;
            };
            let plausible = scan_shape.fields.iter().any(|field| match field {
                ConstructorField::Const(operand) => {
                    matches!(operand.ty(&self.body.local_decls, self.tcx()).kind(), ty::Closure(..))
                }
                ConstructorField::Input(input) => scan_args.get(input - 1).is_some_and(|arg| {
                    Self::type_may_bear_closure(self.place_ty_of(&arg.node), 0)
                }),
            });
            if !plausible {
                continue;
            }
            let dest_ty = self.place_ty(*scan_dest);
            let ty::Adt(dest_def, dest_args) = dest_ty.kind() else {
                continue;
            };
            let variant_def = dest_def.variant(scan_shape.variant);
            if variant_def.fields.len() != scan_shape.fields.len() {
                continue;
            }
            // A field slot needs an owned initial value. Types without a
            // machine zero — the inner iterator is the canonical case — can
            // still decompose when the construction is hoistable: every
            // material field comes from a direct move of a machine input
            // used exactly once in this body, so evaluating the pure
            // constructor at preamble time cannot cross any read.
            // Hoisting evaluates the construction at preamble time, before
            // any branching of the body. To dominate every reachable block,
            // START_BLOCK included, the construction must sit in START_BLOCK
            // itself: anything later can be skipped by an early return or
            // preceded by a panic, and both reorder the input's move and drop.
            let dominates_all = scan_bb_index == mir::START_BLOCK;
            let scan_env_snapshot = env.clone();
            let mut hoist_inputs: HashMap<usize, String> = HashMap::new();
            let mut hoistable = dominates_all;
            for field in &scan_shape.fields {
                let ConstructorField::Input(input) = field else {
                    continue;
                };
                let Some(arg) = scan_args.get(input - 1) else {
                    hoistable = false;
                    break;
                };
                // rustc uses copy for the final use of a non-Copy input just
                // as it does inside constructor bodies: operationally the
                // value passes whole either way, and genuinely Copy inputs
                // survive any ordering because their uses never consume.
                let (mir::Operand::Move(place) | mir::Operand::Copy(place)) = &arg.node else {
                    hoistable = false;
                    break;
                };
                // MIR threads inputs through straight temporary moves before
                // the call. Follow the chain — every link exactly one use —
                // back to the machine input the value ultimately is.
                let mut resolved = place.local;
                let mut chain_ok = !place.projection.is_empty() == false;
                for _ in 0..8 {
                    if !chain_ok {
                        break;
                    }
                    if resolved.as_usize() >= 1 && resolved.as_usize() <= self.body.arg_count {
                        break;
                    }
                    let mut moved_from = None;
                    let mut writes = 0usize;
                    for data in self.body.basic_blocks.iter() {
                        for statement in &data.statements {
                            let mir::StatementKind::Assign(assign) = &statement.kind else {
                                continue;
                            };
                            let (dest, rvalue) = &**assign;
                            if dest.projection.is_empty() && dest.local == resolved {
                                writes += 1;
                                if let mir::Rvalue::Use(mir::Operand::Move(src), _) = rvalue {
                                    moved_from = Some(*src);
                                }
                            }
                        }
                    }
                    if writes != 1 {
                        chain_ok = false;
                        break;
                    }
                    let Some(src) = moved_from else {
                        chain_ok = false;
                        break;
                    };
                    if !src.projection.is_empty() {
                        chain_ok = false;
                        break;
                    }
                    resolved = src.local;
                }
                if !chain_ok
                    || resolved.as_usize() < 1
                    || resolved.as_usize() > self.body.arg_count
                {
                    hoistable = false;
                    break;
                }
                // The hoisted move must be the input's only use: any other
                // read would observe the value after the preamble moved it.
                use mir::visit::{PlaceContext, Visitor};
                struct UseCount(Vec<usize>);
                impl<'tcx> Visitor<'tcx> for UseCount {
                    fn visit_local(&mut self, local: mir::Local, context: PlaceContext, _: mir::Location) {
                        if context.is_use() {
                            self.0[local.as_usize()] += 1;
                        }
                    }
                }
                let mut counter = UseCount(vec![0; self.body.local_decls.len()]);
                counter.visit_body(self.body);
                // Drop uses do not count: once the input is moved into the
                // construction the drop flag is false, so the terminator is
                // dead exactly as it is inside the callee.
                let drop_uses = self
                    .body
                    .basic_blocks
                    .iter()
                    .filter(|data| {
                        matches!(
                            &data.terminator().kind,
                            mir::TerminatorKind::Drop { place: drop_place, .. }
                                if drop_place.local == resolved
                        )
                    })
                    .count();
                if counter.0[resolved.as_usize()] != 1 + drop_uses {
                    hoistable = false;
                    break;
                }
                // Evaluate the resolved machine input, not the call operand:
                // the temporaries of the move chain do not exist at preamble
                // time, but the input they carry does.
                let resolved_operand = mir::Operand::Move(mir::Place::from(resolved));
                match self.eval_operand(&resolved_operand, &scan_env_snapshot) {
                    Ok(value) if !value.text.is_empty() => {
                        hoist_inputs.insert(*input, value.text);
                    }
                    _ => {
                        // Closure and virtual inputs need no slot at all.
                    }
                }
            }
            let mut slots = Vec::new();
            let mut possible = true;
            for (index, field_def) in variant_def.fields.iter().enumerate() {
                // dest_args are already instantiated in this frame's terms
                // (place_ty instantiates), so the field type they produce is
                // final: re-instantiating would substitute outer-frame
                // parameters through the wrong frame's arguments.
                let field_ty = self.normalize_ty(
                    field_def.ty(self.tcx(), dest_args).skip_normalization(),
                );
                let name = format!(
                    "baMa{}x{}f{}",
                    self.depth,
                    scan_dest.local.as_usize(),
                    index
                );
                let zeroable = self
                    .machine_zero(field_ty)
                    .ok()
                    .zip(self.machine_local_type(field_ty).ok());
                if let Some((zero_text, rendered_text)) = zeroable {
                    slots.push(Some((name, rendered_text, zero_text)));
                    continue;
                }
                // No zero: the hoist must cover this field with a real value.
                let hoist_text = match scan_shape.fields.get(index) {
                    Some(ConstructorField::Input(input)) => hoist_inputs.get(input).cloned(),
                    _ => None,
                };
                let rendered = self.machine_local_type(field_ty);
                if let (Some(init), Ok(rendered)) = (hoist_text, rendered) {
                    slots.push(Some((name, rendered, init)));
                } else {
                    slots.push(None);
                    if !Self::type_may_bear_closure(field_ty, 0) {
                        possible = false;
                    }
                }
            }
            if !hoistable {
                // Without single-use direct inputs the construction order is
                // load-bearing: only zeroable fields may decompose.
                for (index, slot) in slots.iter().enumerate() {
                    if slot.is_none()
                        && matches!(scan_shape.fields.get(index), Some(ConstructorField::Input(_)))
                    {
                        let field_ty = self.normalize_ty(
                            variant_def.fields[rustc_abi::FieldIdx::from_usize(index)].ty(self.tcx(), dest_args).skip_normalization(),
                        );
                        if !Self::type_may_bear_closure(field_ty, 0) {
                            possible = false;
                        }
                    }
                }
            }
            if possible {
                let mut born = HashSet::new();
                for (index, slot) in slots.iter().enumerate() {
                    if let Some(slot) = slot {
                        declarations.push(format!("let {}: {} = {}", slot.0, slot.1, slot.2));
                        if matches!(
                            scan_shape.fields.get(index),
                            Some(ConstructorField::Input(input)) if hoist_inputs.contains_key(input)
                        ) && self.machine_zero(
                            self.normalize_ty(
                                variant_def.fields[rustc_abi::FieldIdx::from_usize(index)]
                                    .ty(self.tcx(), dest_args)
                                    .skip_normalization(),
                            ),
                        )
                        .is_err()
                        {
                            born.insert(index);
                        }
                    }
                }
                decomposition.insert(scan_dest.local, slots);
                hoisted_slots.insert(scan_dest.local, born);
            }
        }
        let result_name = format!("baMa{}x{}", self.depth, mir::RETURN_PLACE.as_usize());
        // Runtime-check operands are compilation constants. Prune the edge
        // they cannot take so optional UB-check bodies are not compiled at
        // all; other edges remain conservatively reachable.
        let mut reachable = HashSet::from([mir::BasicBlock::ZERO]);
        let mut traps = HashSet::new();
        let mut worklist = vec![mir::BasicBlock::ZERO];
        while let Some(bb) = worklist.pop() {
            if self.formatted_panic(bb) {
                traps.insert(bb);
                continue;
            }
            let body = self.body;
            let terminator = body.basic_blocks[bb].terminator();
            let edges: Vec<mir::BasicBlock> = match &terminator.kind {
                mir::TerminatorKind::SwitchInt { discr, targets } => {
                    let check_value = match discr {
                        mir::Operand::RuntimeChecks(checks) => {
                            Some(u128::from(checks.value(self.tcx().sess)))
                        }
                        _ => self
                            .abstract_operand_range(discr, (bb, body.basic_blocks[bb].statements.len()), &env, 12)
                            .and_then(|(min, max)| (min == max).then_some(min)),
                    };
                    if let Some(value) = check_value {
                        targets.successors_for_value(value).collect()
                    } else {
                        terminator.successors().collect()
                    }
                }
                _ => terminator.successors().collect(),
            };
            for target in edges {
                if reachable.insert(target) {
                    worklist.push(target);
                }
            }
        }
        // The entry block can execute outside the dispatch loop when no
        // edge of the CFG ever targets it again: it runs exactly once,
        // before every other block, and nothing in it can observe
        // loop-carried state because there is no loop yet. Moves of
        // invariant caller slots — the iterator a consumer is about to
        // fuse, typically — then happen in the prelude rather than inside
        // the while body, where Blood would read them as potential
        // re-moves. Effect order, drops and early returns are unchanged:
        // the same statements run in the same order at the same program
        // point, only the textual nesting differs.
        let start_reentered = self.body.basic_blocks.iter().any(|data| {
            data.terminator()
                .successors()
                .any(|target| target == mir::START_BLOCK)
        });
        let separate_entry = !start_reentered;
        // Blood re-verifies moves textually: a move inside the dispatch
        // loop is only chainable when the slot is written again inside
        // the loop. Writes in the separated entry prelude do not count —
        // they execute before the loop, not within each iteration.
        {
            let mut loop_writes = std::collections::HashSet::new();
            for (bb, data) in self.body.basic_blocks.iter_enumerated() {
                if separate_entry && bb == mir::START_BLOCK {
                    continue;
                }
                for statement in data.statements.iter() {
                    if let mir::StatementKind::Assign(assign) = &statement.kind
                        && assign.0.projection.is_empty()
                    {
                        loop_writes.insert(assign.0.local);
                    }
                }
                if let mir::TerminatorKind::Call { destination, .. } = &data.terminator().kind
                    && destination.projection.is_empty()
                {
                    loop_writes.insert(destination.local);
                }
            }
            *self.machine_loop_writes.borrow_mut() = loop_writes;
            let mut write_blocks: std::collections::HashMap<mir::Local, Vec<mir::BasicBlock>> = std::collections::HashMap::new();
            for (bb, data) in self.body.basic_blocks.iter_enumerated() {
                if separate_entry && bb == mir::START_BLOCK {
                    continue;
                }
                for statement in data.statements.iter() {
                    if let mir::StatementKind::Assign(assign) = &statement.kind
                        && assign.0.projection.is_empty()
                    {
                        write_blocks.entry(assign.0.local).or_default().push(bb);
                    }
                }
                if let mir::TerminatorKind::Call { destination, .. } = &data.terminator().kind
                    && destination.projection.is_empty()
                {
                    write_blocks.entry(destination.local).or_default().push(bb);
                }
            }
            *self.machine_write_blocks.borrow_mut() = write_blocks;
            // A move inside a block that cannot execute twice is not a
            // re-move hazard even textually: control reaches it once per
            // machine evaluation, exactly as the separated entry. Blood's
            // own flow analysis accepts those moves, so the gate restricts
            // itself to blocks a cycle can revisit.
            let mut cyclic = std::collections::HashSet::new();
            for (bb, _) in self.body.basic_blocks.iter_enumerated() {
                let mut seen = std::collections::HashSet::new();
                let mut worklist: Vec<mir::BasicBlock> = self.body.basic_blocks[bb]
                    .terminator()
                    .successors()
                    .collect();
                while let Some(next) = worklist.pop() {
                    if next == bb {
                        cyclic.insert(bb);
                        break;
                    }
                    if seen.insert(next) {
                        worklist.extend(self.body.basic_blocks[next].terminator().successors());
                    }
                }
            }
            *self.machine_cyclic_blocks.borrow_mut() = cyclic;
        }
        let mut prelude: Vec<String> = Vec::new();
        let mut arms = Vec::new();
        for (bb, data) in self.body.basic_blocks.iter_enumerated() {
            if !reachable.contains(&bb) {
                continue;
            }
            if cells.is_some() && data.is_cleanup {
                // A failed borrow traps, so unwinding paths are unreachable.
                continue;
            }
            self.machine_in_entry_prelude
                .set(separate_entry && bb == mir::START_BLOCK);
            self.machine_current_cyclic
                .set(self.machine_cyclic_blocks.borrow().contains(&bb));
            self.machine_current_bb.set(bb);
            let mut lines = Vec::new();
            let proven_diverging_trap = match &data.terminator().kind {
                mir::TerminatorKind::Call { func, args, target: None, .. } => {
                    let func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
                    if let ty::FnDef(id, panic_args) = *func_ty.kind() {
                        use crate::LangItem;
                        let panic_lang = [
                            LangItem::Panic,
                            LangItem::PanicNounwind,
                            LangItem::PanicFmt,
                            LangItem::PanicDisplay,
                            LangItem::PanicBoundsCheck,
                            LangItem::PanicMisalignedPointerDereference,
                            LangItem::PanicCannotUnwind,
                            LangItem::PanicInCleanup,
                            LangItem::PanicAddOverflow,
                            LangItem::PanicSubOverflow,
                            LangItem::PanicMulOverflow,
                            LangItem::PanicDivOverflow,
                            LangItem::PanicRemOverflow,
                            LangItem::PanicNegOverflow,
                            LangItem::PanicShrOverflow,
                            LangItem::PanicShlOverflow,
                            LangItem::PanicDivZero,
                            LangItem::PanicRemZero,
                            LangItem::PanicNullPointerDereference,
                            LangItem::PanicNullReferenceConstructed,
                            LangItem::PanicInvalidEnumConstruction,
                        ]
                        .iter()
                        .any(|item| self.tcx().is_lang_item(id, *item));
                        panic_lang
                            || (matches!(
                                self.tcx().def_path_str(id).as_str(),
                                "core::panicking::assert_failed" | "std::panicking::assert_failed"
                            ) && {
                                let types: Vec<_> = panic_args.skip_binder().types().collect();
                                types.len() == 2
                                    && types.iter().all(|ty| self.inert_debug_data(*ty, 0))
                                    && matches!(args.as_ref(), [_, _, _, message]
                                        if matches!(message.node, mir::Operand::Constant(_)))
                            })
                            || self.tcx().is_intrinsic(id, rustc_span::sym::abort)
                    } else {
                        false
                    }
                }
                _ => false,
            };
            let mut statements = data.statements.as_slice();
            if traps.contains(&bb) {
                // A promoted integer may only be representable as a reference
                // in MIR. Discard the trailing pure formatting temporaries
                // together, retaining every preceding write or effect.
                while let Some((last, prefix)) = statements.split_last()
                    && self.format_temporary(last)
                {
                    statements = prefix;
                }
            }
            for statement in statements {
                match &statement.kind {
                    mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => (),
                    mir::StatementKind::Nop | mir::StatementKind::FakeRead(_) => (),
                    mir::StatementKind::Intrinsic(intrinsic)
                        if matches!(**intrinsic, mir::NonDivergingIntrinsic::Assume(_)) =>
                    {
                        ()
                    }
                    mir::StatementKind::Assign(assign) => {
                        let (dest, rvalue) = &**assign;
                        if metadata_sources.contains_key(&dest.local) {
                            continue;
                        }
                        if let Some(cells) = cells
                            && cells.assign(self, &env, *dest, rvalue, &mut lines)?
                        {
                            continue;
                        }
                        // A shared borrow of a closure is still the same
                        // inline closure value; only mutable borrows of other
                        // places become assignable aliases below.
                        if let mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place) = rvalue
                            && dest.projection.is_empty()
                            && place.projection.is_empty()
                            && self.closures.borrow().contains_key(&place.local)
                        {
                            if self.assignments(dest.local) != 1 {
                                return Err("machine reassigned closure borrow".into());
                            }
                            self.closure_refs
                                .borrow_mut()
                                .insert(dest.local, place.local);
                            continue;
                        }
                        // A mutable borrow is not a value: record the alias so
                        // mutation methods through it write the real place.
                        if let mir::Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place) = rvalue
                            && dest.projection.is_empty()
                        {
                            if place.projection.is_empty()
                                && self.closures.borrow().contains_key(&place.local)
                            {
                                if self.assignments(dest.local) != 1 {
                                    return Err("machine reassigned closure borrow".into());
                                }
                                self.closure_refs
                                    .borrow_mut()
                                    .insert(dest.local, place.local);
                                continue;
                            }
                            let fixed_index = place.projection.iter().all(|elem| match elem {
                                mir::PlaceElem::Index(local) => self.assignments(local) == 1,
                                _ => true,
                            });
                            if self.assignments(dest.local) != 1 || !fixed_index {
                                return Err("machine reassigned mutable borrow".into());
                            }
                            // A reborrow of a closure held virtually inside
                            // a decomposed adapter — `&mut self.f` inside
                            // Map::next is the canonical case — is not a
                            // place at all: the closure only ever gets
                            // called, so register the reborrow local as the
                            // closure itself and let the ordinary
                            // closure-call machinery inline its body at the
                            // call site.
                            let closure_shape = {
                                let base_shape = if let Some(shape) =
                                    self.alias_shapes.borrow().get(&place.local).cloned()
                                {
                                    Some(shape)
                                } else {
                                    env.get(&place.local).map(|value| value.shape.clone())
                                };
                                let mut cursor = base_shape;
                                for elem in place.projection {
                                    cursor = match (cursor, elem) {
                                        (Some(shape), mir::PlaceElem::Deref) => Some(shape),
                                        (Some(MirShape::Adt { fields, .. }), mir::PlaceElem::Field(field, _))
                                        | (Some(MirShape::Tuple(fields)), mir::PlaceElem::Field(field, _)) => {
                                            fields.get(field.as_usize()).map(|value| value.shape.clone())
                                        }
                                        _ => None,
                                    };
                                }
                                cursor
                            };
                            if let Some(MirShape::Closure(closure_id, closure_args, captures)) =
                                closure_shape
                            {
                                self.closures.borrow_mut().insert(
                                    dest.local,
                                    (closure_id, closure_args, captures),
                                );
                                continue;
                            }
                            // A reborrowed callable parameter is not a place
                            // either: the callable only ever gets invoked.
                            // Resolve the structural walk to the carried
                            // value and bind the reborrow local to it, so the
                            // call site reads the caller's variable directly.
                            if matches!(closure_shape, Some(MirShape::CallableParam(..))) {
                                let base_value = env.get(&place.local).cloned().or_else(|| {
                                    self.alias_shapes
                                        .borrow()
                                        .get(&place.local)
                                        .cloned()
                                        .map(|shape| MirValue {
                                            text: String::new(),
                                            ty: self.place_ty(*place),
                                            shape,
                                        })
                                });
                                let mut cursor = base_value;
                                for elem in place.projection {
                                    cursor = match (cursor, elem) {
                                        // Only the builtin reference deref is
                                        // transparent: a Deref impl could run
                                        // arbitrary code, so anything else
                                        // refuses.
                                        (Some(value), mir::PlaceElem::Deref)
                                            if matches!(value.ty.kind(), ty::Ref(..)) =>
                                        {
                                            Some(value)
                                        }
                                        (Some(value), mir::PlaceElem::Field(field, _)) => {
                                            match &value.shape {
                                                MirShape::Adt { fields, .. } | MirShape::Tuple(fields) => {
                                                    fields.get(field.as_usize()).cloned()
                                                }
                                                _ => None,
                                            }
                                        }
                                        _ => None,
                                    };
                                }
                                let Some(resolved) = cursor else {
                                    return Err("machine callable reborrow".into());
                                };
                                // The reborrow must resolve to a value with a
                                // proven textual origin — the caller's own
                                // variable. An empty text means the origin was
                                // synthesized here and the call would read
                                // nothing.
                                if resolved.text.is_empty() {
                                    return Err("machine callable reborrow origin".into());
                                }
                                if self.assignments(dest.local) != 1 {
                                    return Err("machine reassigned callable borrow".into());
                                }
                                env.insert(dest.local, resolved);
                                continue;
                            }
                            // A decomposed virtual adapter has no single
                            // place text: its state lives in the machine
                            // locals of its fields. The borrow must carry
                            // the referent's structural shape so writes
                            // through it keep routing to those locals —
                            // including across a nested machine boundary,
                            // where the reference becomes the receiver.
                            // The structural probe is only a probe: places
                            // that do not evaluate structurally — raw pointer
                            // dereferences among them — fall through to the
                            // ordinary place-target computation unharmed.
                            if let Ok(referent) = self.eval_place(*place, &env)
                                && referent.text.is_empty()
                                && matches!(
                                    referent.shape,
                                    MirShape::Adt { .. } | MirShape::Tuple(_)
                                )
                            {
                                self.aliases
                                    .borrow_mut()
                                    .insert(dest.local, String::new());
                                self.alias_shapes
                                    .borrow_mut()
                                    .insert(dest.local, referent.shape);
                                continue;
                            }
                            let (target, shape) = self.machine_place_target_shape(*place, &env)?;
                            self.aliases.borrow_mut().insert(dest.local, target);
                            self.alias_shapes.borrow_mut().insert(dest.local, shape);
                            continue;
                        }
                        // A closure aggregate is not a Blood value: record the
                        // definition and captures for inline evaluation.
                        if let mir::Rvalue::Aggregate(boxed, operands) = rvalue
                            && let mir::AggregateKind::Closure(id, closure_args) = **boxed
                            && dest.projection.is_empty()
                        {
                            // Closure args carry the enclosing body's generics
                            // as their prefix: like every type read from this
                            // body they are instantiated exactly once, so the
                            // closure body's own instantiation below never
                            // sees the parent's parameter indices unresolved.
                            let closure_args = self.instantiate(closure_args);
                            if self.assignments(dest.local) != 1 {
                                return Err("machine reassigned closure".into());
                            }
                            // The closure runs in a later block: store the
                            // captures now, before their sources change.
                            let typing_env = self
                                .lower
                                .program
                                .types
                                .typing_env
                                .borrow()
                                .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
                            let mut captures = Vec::new();
                            for (index, operand) in operands.iter().enumerate() {
                                let value = self.eval_operand(operand, &env)?;
                                if matches!(value.shape, MirShape::MutablePlace)
                                    && let ty::Ref(_, inner, hir::Mutability::Mut) = *value.ty.kind()
                                    && self.flatten_option(inner).is_some()
                                {
                                    // FnMut borrows the same cursor that previous next()
                                    // calls advanced. Preserve its stable place, not a copy.
                                    captures.push(value);
                                    continue;
                                }
                                // A capture that is itself a reborrowed closure
                                // is second-class exactly like the closure it
                                // resolves to: the wrapper only ever invokes it,
                                // so the virtual shape crosses into the capture
                                // vector unmaterialized — there is no machine
                                // slot a mutable borrow could zero-initialise.
                                if matches!(value.shape, MirShape::Closure(..))
                                    && value.text.is_empty()
                                {
                                    captures.push(value);
                                    continue;
                                }
                                if !value.ty.is_freeze(self.tcx(), typing_env) {
                                    return Err("machine closure capture interior mutability".into());
                                }
                                let name = format!(
                                    "baMaCap{}x{}x{index}",
                                    self.depth,
                                    dest.local.as_usize()
                                );
                                let zero = self.machine_zero(value.ty)?;
                                let rendered = self.machine_local_type(value.ty)?;
                                declarations.push(format!("let {name}: {rendered} = {zero}"));
                                lines.push(format!("{name} = {}", value.text));
                                captures.push(self.value(name, value.ty));
                            }
                            self.closures
                                .borrow_mut()
                                .insert(dest.local, (id, closure_args, captures));
                            continue;
                        }
                        // Moves propagate the alias.
                        if let mir::Rvalue::Use(operand, _) = rvalue
                            && let mir::Operand::Move(place) | mir::Operand::Copy(place) = operand
                            && place.projection.is_empty()
                            && dest.projection.is_empty()
                        {
                            let target = self.aliases.borrow().get(&place.local).cloned();
                            let closure = self.closures.borrow().get(&place.local).cloned();
                            let closure_ref = self.closure_refs.borrow().get(&place.local).copied();
                            if (target.is_some() || closure.is_some() || closure_ref.is_some())
                                && self.assignments(dest.local) != 1
                            {
                                return Err("machine reassigned alias".into());
                            }
                            if let Some(target) = target {
                                let shape = self
                                    .alias_shapes
                                    .borrow()
                                    .get(&place.local)
                                    .cloned()
                                    .unwrap_or(MirShape::MutablePlace);
                                self.aliases.borrow_mut().insert(dest.local, target);
                                self.alias_shapes.borrow_mut().insert(dest.local, shape);
                                continue;
                            }
                            if let Some(closure) = closure {
                                self.closures.borrow_mut().insert(dest.local, closure);
                                continue;
                            }
                            if let Some(closure_ref) = closure_ref {
                                self.closure_refs
                                    .borrow_mut()
                                    .insert(dest.local, closure_ref);
                                continue;
                            }
                        }
                        let ty = self.place_ty(*dest);
                        let value = if let mir::Rvalue::UnaryOp(mir::UnOp::PtrMetadata, op) = rvalue
                            && let Some(local) = op.place().and_then(|p| p.as_local())
                            && let Some(&source) = metadata_sources.get(&local)
                        {
                            let slice = self.eval_place(source, &env)?;
                            let len = if let MirShape::MutSliceAddress { start, end, .. } = &slice.shape {
                                format!("({end} - {start})")
                            } else {
                                format!("({}).len()", slice.text)
                            };
                            self.value(len, ty)
                        } else {
                            self.eval_rvalue(rvalue, ty, &env)?
                        };
                        if self.machine_mut_view_write(*dest, &value, &env, &mut lines)? {
                            continue;
                        }
                        if dest.projection.is_empty() {
                            if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                                && matches!(value.shape, MirShape::MutablePlace | MirShape::MutSliceAddress { .. })
                                && self.flatten_option(ty.peel_refs()).is_some()
                                && self.assignments(dest.local) == 1
                            {
                                if matches!(value.shape, MirShape::MutSliceAddress { .. }) {
                                    self.alias_shapes
                                        .borrow_mut()
                                        .insert(dest.local, value.shape.clone());
                                }
                                self.aliases.borrow_mut().insert(dest.local, value.text);
                                continue;
                            }
                            if env.get(&dest.local).is_none() {
                                if self.assignments(dest.local) != 1 {
                                    return Err("machine reassigned opaque local".into());
                                }
                                // A copy through a capture projection still
                                // resolves to the virtual closure: the local
                                // is second-class exactly like the capture it
                                // copies, so it joins the closure table
                                // instead of materialising a slot whose type
                                // the machine cannot even name.
                                if let MirShape::Closure(id, closure_args, captures) = &value.shape
                                    && value.text.is_empty()
                                {
                                    self.closures.borrow_mut().insert(
                                        dest.local,
                                        (*id, *closure_args, captures.clone()),
                                    );
                                    continue;
                                }
                                if !matches!(value.shape, MirShape::MutSliceAddress { .. })
                                    && let Err(type_error) = self.machine_local_type(value.ty)
                                {
                                    return Err(format!(
                                        "machine opaque local type {}: {type_error}",
                                        value.ty
                                    ));
                                }
                                if dest.local == mir::RETURN_PLACE
                                    && matches!(value.shape, MirShape::MutSliceAddress { .. })
                                {
                                    self.aliases.borrow_mut().insert(dest.local, value.text.clone());
                                    self.alias_shapes.borrow_mut().insert(dest.local, value.shape.clone());
                                }
                                env.insert(dest.local, value);
                                continue;
                            }
                            if Self::shape_has_address(&value.shape) {
                                if self.assignments(dest.local) != 1 {
                                    return Err("machine reassigned box address".into());
                                }
                                if let Some(slot) = env.get_mut(&dest.local) {
                                    slot.shape = value.shape.clone();
                                }
                            } else if matches!(value.shape, MirShape::ScalarConst(_) | MirShape::ScalarRange { .. })
                                && self.assignments(dest.local) == 1
                            {
                                if let Some(slot) = env.get_mut(&dest.local) {
                                    slot.shape = value.shape.clone();
                                }
                            }
                            // A virtual aggregate (closure-bearing adapter)
                            // never touches Blood storage: it lives purely in
                            // the environment for dissolution consumers. The
                            // local is single-assignment by construction of
                            // the consumer MIR, and any reassignment or loop
                            // re-entry use is rejected rather than emitted.
                            if value.text.is_empty()
                                && matches!(value.shape, MirShape::Adt { .. } | MirShape::Tuple(_))
                            {
                                if self.assignments(dest.local) != 1 {
                                    return Err("machine reassigned virtual aggregate".into());
                                }
                                // rustc inlines the adapter constructors as
                                // aggregate rvalues, so decomposition happens
                                // here rather than at a call terminator — the
                                // effect is the same: materializable fields
                                // become real machine locals, born zeroed and
                                // assigned exactly where MIR constructs them,
                                // while closure-bearing and virtual fields
                                // stay inside the shape. A material field
                                // without a machine zero cannot be born in
                                // the preamble, and keeping its expression in
                                // the shape would misroute later writes onto
                                // a value that is not a place — the
                                // construction is refused instead.
                                let decompose = |fields: &[MirValue<'tcx>], selfref: &mut Self,
                                                 declarations: &mut Vec<String>,
                                                 lines: &mut Vec<String>|
                                 -> Result<Vec<MirValue<'tcx>>, String> {
                                    let mut out = Vec::new();
                                    for (index, field) in fields.iter().enumerate() {
                                        let stays = Self::shape_bears_closure(&field.shape)
                                            || (field.text.is_empty()
                                                && matches!(
                                                    field.shape,
                                                    MirShape::Adt { .. } | MirShape::Tuple(_)
                                                ));
                                        if stays {
                                            out.push(field.clone());
                                            continue;
                                        }
                                        let zero = selfref.machine_zero(field.ty).map_err(|_| {
                                            "machine virtual aggregate material field without zero"
                                                .to_string()
                                        })?;
                                        let rendered = selfref
                                            .machine_local_type(field.ty)
                                            .map_err(|_| {
                                                "machine virtual aggregate field type".to_string()
                                            })?;
                                        let slot = format!(
                                            "baMa{}x{}f{index}",
                                            selfref.depth,
                                            dest.local.as_usize()
                                        );
                                        declarations.push(format!(
                                            "let {slot}: {rendered} = {zero}"
                                        ));
                                        lines.push(format!("{slot} = {}", field.text));
                                        out.push(MirValue {
                                            text: slot,
                                            ty: field.ty,
                                            shape: MirShape::Plain,
                                        });
                                    }
                                    Ok(out)
                                };
                                let value = match value.shape {
                                    MirShape::Adt { variant, fields } => {
                                        let fields = decompose(&fields, self, &mut declarations, &mut lines)?;
                                        MirValue {
                                            text: String::new(),
                                            ty: value.ty,
                                            shape: MirShape::Adt { variant, fields },
                                        }
                                    }
                                    MirShape::Tuple(fields) => {
                                        let fields = decompose(&fields, self, &mut declarations, &mut lines)?;
                                        MirValue {
                                            text: String::new(),
                                            ty: value.ty,
                                            shape: MirShape::Tuple(fields),
                                        }
                                    }
                                    _ => value,
                                };
                                env.insert(dest.local, value);
                                continue;
                            }
                            let Some(slot_value) = env.get(&dest.local) else {
                                return Err("machine undeclared local write".into());
                            };
                            let slot = slot_value.text.clone();
                            let stored = self.wrap_option_write(dest.local, &value.text);
                            lines.push(format!("{slot} = {stored}"));
                        } else {
                            let target = self.machine_place_target(*dest, &env)?;
                            lines.push(format!("{target} = {}", value.text));
                        }
                    }
                    _ => {
                        return Err("machine statement".into());
                    }
                }
            }
            let exit = "4294967295u32";
            match &data.terminator().kind {
                mir::TerminatorKind::Goto { target } => {
                    lines.push(format!("baMbb = {}u32", target.as_u32()));
                }
                mir::TerminatorKind::Return => {
                    lines.push(format!("baMbb = {exit}"));
                }
                mir::TerminatorKind::Unreachable => {
                    lines.push("assert false".into());
                }
                mir::TerminatorKind::SwitchInt { discr, targets } => {
                    let discr = self.eval_operand(discr, &env)?;
                    let width = self
                        .lower
                        .scalar_width(discr.ty)
                        .ok_or("machine switch type")?;
                    let suffix = self.lower.ty(discr.ty)?;
                    let mut chain = format!("{}u32", targets.otherwise().as_u32());
                    let cases: Vec<_> = targets.iter().collect();
                    for (value, target) in cases.iter().rev() {
                        let literal = self.lower.render_scalar(discr.ty, *value, width, &suffix)?;
                        chain = format!(
                            "(if {} == {literal} {{ {}u32 }} else {{ {chain} }})",
                            discr.text,
                            target.as_u32()
                        );
                    }
                    lines.push(format!("baMbb = {chain}"));
                }
                mir::TerminatorKind::Assert {
                    cond,
                    expected,
                    target,
                    ..
                } => {
                    let cond = self.eval_operand(cond, &env)?;
                    lines.push(format!("assert {} == {expected}", cond.text));
                    lines.push(format!("baMbb = {}u32", target.as_u32()));
                }
                mir::TerminatorKind::Drop { place, target, .. } => {
                    let ty = self.place_ty(*place);
                    if let Some(cells) = cells {
                        cells.release(ty, cells.slot(*place)?, &mut lines)?;
                    } else if self.lower.program.types.has_observable_drop(ty, ty::TypingEnv::post_analysis(self.tcx(), self.lower.id))
                        && !(data.is_cleanup && self.cloned_getter_input(*place, ty))
                    {
                        return Err("machine observable drop".into());
                    }
                    // Ordinary deallocation without user drop glue is unobservable.
                    lines.push(format!("baMbb = {}u32", target.as_u32()));
                }
                mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target,
                    ..
                } => {
                    let Some(next) = target.as_ref().filter(|_| !traps.contains(&bb)) else {
                        if !proven_diverging_trap && !traps.contains(&bb) {
                            return Err("machine diverging call".into());
                        }
                        // Keep the preceding statements: their assignments may
                        // perform the observable effects of this block. Only the
                        // final operation is replaced by a trap, and only when
                        // rustc identifies it as a panic entrypoint or abort
                        // intrinsic through a lang item/intrinsic query.
                        lines.push("assert false".into());
                        let arm = format!(
                            "if baMbb == {}u32 {{
{}
}}",
                            bb.as_u32(),
                            lines.join("
")
                        );
                        arms.push(arm);
                        continue;
                    };
                    let func_ty = self.instantiate(func.ty(&self.body.local_decls, self.tcx()));
                    let ty::FnDef(id, nested_args) = *func_ty.kind() else {
                        return Err("machine indirect call".into());
                    };
                    let nested_args = nested_args.skip_binder();
                    if let Some(cells) = cells {
                        let mut values = Vec::new();
                        for arg in args {
                            values.push(cells.operand(self, &arg.node, &env)?);
                        }
                        cells.call(self, id, nested_args, &values, *destination, &mut lines)?;
                        lines.push(format!("baMbb = {}u32", next.as_u32()));
                        arms.push(format!(
                            "if baMbb == {}u32 {{\n{}\n}}",
                            bb.as_u32(),
                            lines.join("\n")
                        ));
                        continue;
                    }
                    // Mutation methods of the standard containers through a
                    // recorded alias write the original place in Blood, which
                    // is exactly the Rust write-through semantics.
                    let mut mutation_done = false;
                    let alias_receiver = args.first().and_then(|first| {
                        let (mir::Operand::Move(place) | mir::Operand::Copy(place)) = &first.node
                        else {
                            return None;
                        };
                        if !place.projection.is_empty() {
                            return None;
                        }
                        self.aliases.borrow().get(&place.local).cloned()
                    });
                    if let Some(receiver) = alias_receiver {
                        // Inherent Vec::push: recognise the implementor by
                        // its diagnostic item, not by a rendered path.
                        let vec_push = self.tcx().item_name(id).as_str() == "push"
                            && args.len() == 2
                            && self
                                .tcx()
                                .impl_of_assoc(id)
                                .and_then(|impl_id| {
                                    self.tcx().type_of(impl_id).skip_binder().ty_adt_def()
                                })
                                .is_some_and(|def| {
                                    self.tcx()
                                        .is_diagnostic_item(rustc_span::sym::Vec, def.did())
                                });
                        if vec_push {
                            let value = self.eval_operand(&args[1].node, &env)?;
                            lines.push(format!("{receiver}.push({})", value.text));
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            mutation_done = true;
                        }
                        let string_edit = self.lower.inherent_string_method(id);
                        if string_edit
                            && args.len() == 2
                            && matches!(self.tcx().item_name(id).as_str(), "reserve" | "reserve_exact")
                        {
                            let value = self.eval_operand(&args[1].node, &env)?;
                            let max = (1u64
                                << (self.tcx().data_layout.pointer_size().bits() - 1))
                                - 1;
                            lines.push(format!(
                                "assert {} <= {max}u64 - {receiver}.len()",
                                value.text
                            ));
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            mutation_done = true;
                        }
                        if string_edit
                            && self.tcx().item_name(id).as_str() == "push"
                            && args.len() == 2
                            && self.instantiate_ty(args[1].node.ty(&self.body.local_decls, self.tcx())) == self.tcx().types.char
                        {
                            let value = self.eval_operand(&args[1].node, &env)?;
                            lines.push(format!("std.text.push_scalar(mut {receiver}, {})", value.text));
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            mutation_done = true;
                        }
                        if string_edit
                            && self.tcx().item_name(id).as_str() == "push_str"
                            && args.len() == 2
                            && matches!(
                                self.instantiate_ty(args[1].node.ty(&self.body.local_decls, self.tcx())).kind(),
                                ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str()
                            )
                        {
                            let value = self.eval_operand(&args[1].node, &env)?;
                            lines.push(format!("std.text.push(mut {receiver}, {})", value.text));
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            mutation_done = true;
                        }
                    }
                    if mutation_done {
                        arms.push(format!(
                            "if baMbb == {}u32 {{\n{}\n}}",
                            bb.as_u32(),
                            lines.join("\n")
                        ));
                        continue;
                    }
                    // A statically known closure behind a standard `Fn`/`FnMut`
                    // call is still the same closure value: evaluate its MIR inline
                    // and unpack the compiler-generated tuple of call arguments.
                    let method = self.tcx().item_name(id);
                    let fn_trait_call = self
                        .tcx()
                        .trait_of_assoc(id)
                        .is_some_and(|tr| {
                            method.as_str() == "call" && self.tcx().is_lang_item(tr, LangItem::Fn)
                                || method.as_str() == "call_mut"
                                    && self.tcx().is_lang_item(tr, LangItem::FnMut)
                        });
                    if fn_trait_call && args.len() == 2
                        && self.closure_operand(&args[0].node).is_none()
                    {
                        // The receiver may be the caller's own callable
                        // parameter, carried structurally through adapter
                        // fields rather than a statically known closure.
                        if let Ok(receiver) = self.eval_operand(&args[0].node, &env)
                            && let MirShape::CallableParam(moves) = &receiver.shape
                        {
                            let tuple = self.eval_operand(&args[1].node, &env)?;
                            let ty::Tuple(fields) = tuple.ty.kind() else {
                                return Err("machine callable argument tuple".into());
                            };
                            let call_args = match tuple.shape {
                                MirShape::Tuple(fields) => fields,
                                _ => {
                                    if fields.len() != 1 {
                                        return Err("machine callable opaque tuple".into());
                                    }
                                    vec![MirValue {
                                        text: format!("({}).field0", tuple.text),
                                        ty: fields[0],
                                        shape: MirShape::Plain,
                                    }]
                                }
                            };
                            let inputs: Vec<String> = call_args
                                .iter()
                                .enumerate()
                                .map(|(index, value)| {
                                    if moves.get(index).copied().unwrap_or(false) {
                                        format!("move {}", value.text)
                                    } else {
                                        value.text.clone()
                                    }
                                })
                                .collect();
                            let dest_ty = self.local_ty(destination.local);
                            let value = MirValue {
                                text: format!("{}({})", receiver.text, inputs.join(", ")),
                                ty: dest_ty,
                                shape: MirShape::Plain,
                            };
                            if !destination.projection.is_empty() {
                                let target_text = self.machine_place_target(*destination, &env)?;
                                lines.push(format!("{target_text} = {}", value.text));
                            } else if let Some(slot) = env.get(&destination.local) {
                                let stored = self.wrap_option_write(destination.local, &value.text);
                                lines.push(format!("{} = {stored}", slot.text));
                            } else {
                                if self.assignments(destination.local) != 1 {
                                    return Err("machine reassigned callable result".into());
                                }
                                env.insert(destination.local, value);
                            }
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            arms.push(format!(
                                "if baMbb == {}u32 {{\n{}\n}}",
                                bb.as_u32(),
                                lines.join("\n")
                            ));
                            continue;
                        }
                        return Err("machine fnmut receiver".into());
                    }
                    if fn_trait_call && args.len() == 2 {
                        let Some((closure_id, closure_args, captures)) =
                            self.closure_operand(&args[0].node)
                        else {
                            return Err("machine fnmut receiver".into());
                        };
                        let tuple = self.eval_operand(&args[1].node, &env)?;
                        let call_args = match tuple.shape {
                            MirShape::Tuple(fields) => fields,
                            _ => {
                                let ty::Tuple(fields) = tuple.ty.kind() else {
                                    return Err("machine fnmut argument tuple".into());
                                };
                                if fields.iter().any(|field| {
                                    matches!(field.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                                }) {
                                    return Err("machine fnmut opaque mutable tuple".into());
                                }
                                let unary = fields.len() == 1;
                                fields
                                    .iter()
                                    .enumerate()
                                    .map(|(index, field)| MirValue {
                                        text: if unary {
                                            format!("({}).field0", tuple.text)
                                        } else {
                                            format!("({}).{}", tuple.text, index)
                                        },
                                        ty: field,
                                        shape: MirShape::Plain,
                                    })
                                    .collect()
                            }
                        };
                        // An opaque destination is a deferred expression. A
                        // call that uses capture storage must run exactly here.
                        if captures.iter().any(|c| matches!(c.shape, MirShape::ScalarCapture))
                            && !env.contains_key(&destination.local)
                        {
                            return Err("deferred captured closure call".into());
                        }
                        let applied = self.eval_closure_call(
                            closure_id,
                            closure_args,
                            captures,
                            call_args,
                        )?;
                        let dest_ty = self.local_ty(destination.local);
                        let value = MirValue {
                            text: applied,
                            ty: dest_ty,
                            shape: MirShape::Plain,
                        };
                        if !destination.projection.is_empty() {
                            let target_text = self.machine_place_target(*destination, &env)?;
                            lines.push(format!("{target_text} = {}", value.text));
                        } else if let Some(slot) = env.get(&destination.local) {
                            lines.push(format!("{} = {}", slot.text, value.text));
                        } else {
                            if self.assignments(destination.local) != 1 {
                                return Err("machine reassigned opaque call result".into());
                            }
                            env.insert(destination.local, value);
                        }
                        lines.push(format!("baMbb = {}u32", next.as_u32()));
                        arms.push(format!(
                            "if baMbb == {}u32 {{\n{}\n}}",
                            bb.as_u32(),
                            lines.join("\n")
                        ));
                        continue;
                    }

                    // Option combinators with a closure argument: the closure
                    // cannot be a Blood value, so the combination is a match
                    // with the closure machine inline.
                    // A pure constructor callee (semantic MIR shape — single
                    // aggregate of the inputs) is evaluated directly in this
                    // machine. This matters exactly when a field is a
                    // closure: the aggregate stays virtual instead of
                    // crossing the machine boundary, where it could only
                    // materialize. Constructors without closures fall
                    // through to the general nested evaluation unchanged.
                    // The constructor path is only worth evaluating when a
                    // field can actually carry a closure: a direct closure
                    // constant, or an input whose type is a closure or is
                    // type-parameter dependent. Concrete-input constructors
                    // skip the evaluation entirely, so the general fallback
                    // never re-evaluates their operands.
                    let constructor_shape = Self::constructor_shape(self.tcx(), id).filter(|shape| {
                        shape.fields.iter().any(|field| match field {
                            ConstructorField::Const(operand) => {
                                matches!(operand.ty(&self.body.local_decls, self.tcx()).kind(), ty::Closure(..))
                            }
                            ConstructorField::Input(input) => {
                                args.get(input - 1).is_some_and(|arg| {
                                    Self::type_may_bear_closure(self.place_ty_of(&arg.node), 0)
                                })
                            }
                        })
                    });
                    if let Some(shape) = constructor_shape {
                        // Evaluate each input at most once, keyed by the
                        // callee parameter it feeds: the field mapping — not
                        // the call order — decides which value goes where.
                        let mut input_values: HashMap<usize, MirValue<'tcx>> = HashMap::new();
                        let mut field_values = Vec::new();
                        let mut evaluation_failed = false;
                        for field in &shape.fields {
                            match field {
                                ConstructorField::Input(input) => {
                                    let index = *input;
                                    if index < 1 || index > args.len() {
                                        evaluation_failed = true;
                                        break;
                                    }
                                    if !input_values.contains_key(&index) {
                                        match self.eval_operand(&args[index - 1].node, &env) {
                                            Ok(value) => {
                                                input_values.insert(index, value);
                                            }
                                            Err(_) => {
                                                evaluation_failed = true;
                                                break;
                                            }
                                        }
                                    }
                                    let Some(value) = input_values.get(&index) else {
                                        evaluation_failed = true;
                                        break;
                                    };
                                    field_values.push(value.clone());
                                }
                                ConstructorField::Const(operand) => {
                                    let operand_ty = self.place_ty_of(operand);
                                    if let ty::Closure(closure_id, closure_args) = operand_ty.kind()
                                        && let Some(captures) =
                                            self.zst_transparent_captures(closure_args)
                                    {
                                        field_values.push(MirValue {
                                            text: String::new(),
                                            ty: operand_ty,
                                            shape: MirShape::Closure(
                                                *closure_id,
                                                closure_args,
                                                captures,
                                            ),
                                        });
                                    } else {
                                        match self.eval_operand(operand, &env) {
                                            Ok(value) => field_values.push(value),
                                            Err(_) => {
                                                evaluation_failed = true;
                                                break;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                        let virtual_here = !evaluation_failed
                            && field_values.iter().any(|value| {
                                Self::shape_bears_closure(&value.shape)
                                    || (value.text.is_empty()
                                        && matches!(
                                            value.shape,
                                            MirShape::Adt { .. } | MirShape::Tuple(_)
                                        ))
                            });
                        if virtual_here {
                            let dest_ty = self.place_ty(*destination);
                            if !destination.projection.is_empty() {
                                return Err("machine virtual constructor projection".into());
                            }
                            if self.assignments(destination.local) != 1 {
                                return Err("machine reassigned virtual constructor".into());
                            }
                            let Some(field_slots) = decomposition.get(&destination.local) else {
                    return Err("machine virtual constructor without decomposition".into());
                            };
                            // Materializable fields move into their real
                            // machine locals — the only representation that
                            // supports later mutation — while closure-bearing
                            // fields stay virtual inside the shape.
                            let mut decomposed_fields = Vec::new();
                            for (index, field_value) in field_values.into_iter().enumerate() {
                                let stays_virtual = Self::shape_bears_closure(&field_value.shape)
                                    || (field_value.text.is_empty()
                                        && matches!(
                                            field_value.shape,
                                            MirShape::Adt { .. } | MirShape::Tuple(_)
                                        ));
                                if stays_virtual {
                                    decomposed_fields.push(field_value);
                                    continue;
                                }
                                let Some(Some(slot)) = field_slots.get(index) else {
                                    return Err("machine virtual constructor field slot".into());
                                };
                                // A hoisted slot was born carrying this very
                                // value: assigning again would move the input
                                // a second time, after it is already dead.
                                let hoisted = hoisted_slots
                                    .get(&destination.local)
                                    .is_some_and(|born| born.contains(&index));
                                if !hoisted {
                                    lines.push(format!("{} = {}", slot.0, field_value.text));
                                }
                                decomposed_fields.push(MirValue {
                                    text: slot.0.clone(),
                                    ty: field_value.ty,
                                    shape: field_value.shape,
                                });
                            }
                            let value = MirValue {
                                text: String::new(),
                                ty: dest_ty,
                                shape: MirShape::Adt {
                                    variant: shape.variant,
                                    fields: decomposed_fields,
                                },
                            };
                            env.insert(destination.local, value);
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            arms.push(format!(
                                "if baMbb == {}u32 {{\n{}\n}}",
                                bb.as_u32(),
                                lines.join("\n")
                            ));
                            continue;
                        }
                    }

                    let method = self.tcx().item_name(id).as_str().to_owned();
                    let closure_index = match (method.as_str(), args.len()) {
                        ("map" | "and_then" | "is_some_and" | "unwrap_or_else", 2) => Some(1),
                        ("map_or", 3) => Some(2),
                        _ => None,
                    };
                    let closure_input = closure_index.and_then(|index| {
                        match &args[index].node {
                            mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                                if place.projection.is_empty() {
                                    return self.closures.borrow().get(&place.local).cloned();
                                }
                                None
                            }
                            mir::Operand::Constant(constant) => {
                                let constant_ty = self.instantiate_ty(constant.const_.ty());
                                let ty::Closure(closure_id, closure_args) = constant_ty.kind()
                                else {
                                    return None;
                                };
                                self.zst_transparent_captures(closure_args)
                                    .map(|captures| (*closure_id, *closure_args, captures))
                            }
                            mir::Operand::RuntimeChecks(_) => None,
                        }
                    });
                    if let Some((closure_id, closure_args, captures)) = closure_input {
                        let receiver = self.place_ty_of(&args[0].node);
                        let option_method = receiver.ty_adt_def().is_some_and(|def| {
                            self.tcx().is_lang_item(def.did(), crate::LangItem::Option)
                        }) && self.tcx().crate_name(id.krate).as_str() == "core";
                        if closure_index.is_some() && option_method {
                            let ty::Adt(_, option_args) = receiver.kind() else {
                                return Err("machine option receiver".into());
                            };
                            let payload_ty = self.instantiate_ty(option_args.type_at(0));
                            // None consumes the unused predicate. Only move inert
                            // scalar data across this branch, so neither skipping the
                            // closure nor matching the Option can hide drop glue.
                            if method == "is_some_and"
                                && (self.tcx().trait_of_assoc(id).is_some()
                                    || !payload_ty.is_primitive()
                                    || wide_int(payload_ty)
                                    || captures.iter().any(|value| {
                                        let ty = value.ty.peel_refs();
                                        !ty.is_primitive() || wide_int(ty)
                                            || matches!(value.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                                    }))
                            {
                                return Err("machine option predicate ownership".into());
                            }
                            let opt = self.eval_operand(&args[0].node, &env)?;
                            let binding = format!(
                                "baMthen{}x{}",
                                self.depth,
                                destination.local.as_u32()
                            );
                            let binding_value = MirValue {
                                text: binding.clone(),
                                ty: payload_ty,
                                shape: MirShape::Plain,
                            };
                            let call_args = if method == "unwrap_or_else" {
                                Vec::new()
                            } else {
                                vec![binding_value]
                            };
                            let applied = self.eval_closure_call(
                                closure_id,
                                closure_args,
                                captures,
                                call_args,
                            )?;
                            let combined = match method.as_str() {
                                "map" | "and_then" => {
                                    let dest_rendered = self.machine_local_type(
                                        self.instantiate_ty(
                                            self.body.local_decls[destination.local].ty,
                                        ),
                                    )?;
                                    let some_arm = if method == "map" {
                                        format!("{dest_rendered}.Some({applied})")
                                    } else {
                                        applied
                                    };
                                    format!(
                                        "match {} {{ .Some({binding}) => {some_arm}, .None => {dest_rendered}.None }}",
                                        opt.text
                                    )
                                }
                                "is_some_and" => format!(
                                    "match {} {{ .Some({binding}) => {applied}, .None => false }}",
                                    opt.text
                                ),
                                "map_or" => {
                                    let default = self.eval_operand(&args[1].node, &env)?;
                                    format!(
                                        "match {} {{ .Some({binding}) => {applied}, .None => {} }}",
                                        opt.text, default.text
                                    )
                                }
                                "unwrap_or_else" => format!(
                                    "match {} {{ .Some({binding}) => {binding}, .None => {applied} }}",
                                    opt.text
                                ),
                                _ => return Err("machine option combinator".into()),
                            };
                            let target = self
                                .machine_place_target(*destination, &env)
                                .unwrap_or_else(|_| env[&destination.local].text.clone());
                            lines.push(format!("{target} = {combined}"));
                            lines.push(format!("baMbb = {}u32", next.as_u32()));
                            arms.push(format!(
                                "if baMbb == {}u32 {{\n{}\n}}",
                                bb.as_u32(),
                                lines.join("\n")
                            ));
                            continue;
                        }
                    }
                    let mut call_inputs = Vec::new();
                    for operand in args.iter() {
                        call_inputs.push(self.eval_operand(&operand.node, &env)?);
                    }
                    // A by-value input moved straight out of an outer machine
                    // local is re-bound textually inside the dispatch loop by
                    // the nested machine — a move Blood must reject because
                    // the arm can run again. When the source local is never
                    // reassigned (a single write or a parameter never
                    // written), every read observes the same value and MIR
                    // kills the local at the move, so the binding can be
                    // erased entirely: the nested frame aliases the source
                    // slot and no move is ever emitted. Reassignment would
                    // make the aliased value diverge from the value at the
                    // move point, so only the single-assignment case is
                    // proven.
                    let hoist: Vec<bool> = args
                        .iter()
                        .zip(call_inputs.iter())
                        .map(|(operand, input)| {
                            // Copy of a non-Copy type is only emitted by
                            // rustc where the source is dead afterwards —
                            // a last-use consumption. Invariance makes the
                            // aliasing exact either way: the slot value never
                            // changes, so copy/move distinction is moot.
                            let place = match &operand.node {
                                mir::Operand::Move(place) | mir::Operand::Copy(place) => place,
                                _ => return false,
                            };
                            if !place.projection.is_empty()
                                || matches!(input.ty.kind(), ty::Ref(..))
                            {
                                return false;
                            }
                            let data = input.ty;
                            !self.machine_erased_copy(data, 0)
                                && !data.is_unit()
                                // A type with a user-written destructor
                                // observes WHEN it is dropped: the move
                                // destroys it at the end of the nested frame,
                                // the aliased slot at the end of the outer
                                // one. Deallocation-only destruction (Vec and
                                // the adapters) is invisible in Blood, so only
                                // a real Drop impl disqualifies.
                                && !self.lower.program.types.has_observable_drop(
                                    input.ty,
                                    ty::TypingEnv::post_analysis(self.tcx(), self.lower.id),
                                )
                                && self.machine_local_invariant(place.local)
                                && env.get(&place.local).is_some_and(|slot| {
                                    // Only an actual machine slot is invariant:
                                    // an unevaluated or opaque local carries an
                                    // expression whose re-evaluation inside the
                                    // nested frame would duplicate its effects.
                                    slot.text
                                        == format!(
                                            "baMa{}x{}",
                                            self.depth,
                                            place.local.as_usize()
                                        )
                                })
                        })
                        .collect();
                    let dest_ty = self.local_ty(destination.local);
                    let mut value = self.machine_call(id, nested_args, call_inputs, dest_ty, &hoist)?;
                    if let MirShape::MutSliceAddress { setup, .. } = &mut value.shape
                        && let Some(setup_text) = setup.take()
                    {
                        lines.push(setup_text);
                    }
                    if !destination.projection.is_empty() {
                        let target_text = self.machine_place_target(*destination, &env)?;
                        lines.push(format!("{target_text} = {}", value.text));
                    } else if env.contains_key(&destination.local) {
                        let token = Self::shape_has_address(&value.shape);
                        let scalar = matches!(value.shape, MirShape::ScalarConst(_) | MirShape::ScalarRange { .. });
                        if token && self.assignments(destination.local) != 1 {
                            return Err("machine reassigned box address".into());
                        }
                        if (token || scalar) && self.assignments(destination.local) == 1 {
                            if let Some(slot) = env.get_mut(&destination.local) {
                                slot.shape = value.shape.clone();
                            }
                        }
                        let slot = env[&destination.local].text.clone();
                        let stored = self.wrap_option_write(destination.local, &value.text);
                        lines.push(format!("{slot} = {stored}"));
                    } else {
                        if self.assignments(destination.local) != 1 {
                            return Err("machine reassigned opaque call result".into());
                        }
                        let mut value = value;
                        if matches!(dest_ty.kind(), ty::Alias(..)) && self.machine_erased_copy(dest_ty, 0) {
                            // A scalar projection has no structural zero. Store
                            // it at the call terminator so its effects occur
                            // even for an unused result or zero-length vector.
                            let ty = self.lower.ty(dest_ty)?;
                            let slot = format!("baMa{}x{}", self.depth, destination.local.as_usize());
                            declarations.push(format!("let {slot}: Option<{ty}> = Option<{ty}>.None"));
                            lines.push(format!("{slot} = Option<{ty}>.Some({})", value.text));
                            value.text = format!("(match {slot} {{ .Some(v) => v, .None => {{ assert false }} }})");
                        }
                        if destination.local == mir::RETURN_PLACE
                            && matches!(value.shape, MirShape::MutSliceAddress { .. })
                        {
                            self.aliases.borrow_mut().insert(destination.local, value.text.clone());
                            self.alias_shapes.borrow_mut().insert(destination.local, value.shape.clone());
                        }
                        env.insert(destination.local, value);
                    }
                    lines.push(format!("baMbb = {}u32", next.as_u32()));
                }
                mir::TerminatorKind::FalseEdge { real_target, .. }
                | mir::TerminatorKind::FalseUnwind { real_target, .. } => {
                    // Borrow-check artefacts: no runtime effect.
                    lines.push(format!("baMbb = {}u32", real_target.as_u32()));
                }
                mir::TerminatorKind::UnwindResume | mir::TerminatorKind::UnwindTerminate(_) => {
                    // Panics trap in Blood, so unwind paths are never taken.
                    lines.push("assert false".into());
                }
                other => {
                    return Err(format!(
                        "machine terminator {:?}",
                        std::mem::discriminant(other)
                    ));
                }
            }
            let arm = format!(
                "if baMbb == {}u32 {{
{}
}}",
                bb.as_u32(),
                lines.join(
                    "
"
                )
            );
            arms.push(arm);
        }
        // The result leaves the machine scope: a view borrow cannot escape,
        // so a non-Copy result moves out (the variable is dead afterwards).
        let return_ty = self.instantiate_ty(self.body.return_ty());
        let return_data = match return_ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => *inner,
            _ => return_ty,
        };

        if env
            .get(&mir::RETURN_PLACE)
            .is_some_and(|value| Self::shape_has_layout_constant(&value.shape))
        {
            return Err("machine observable layout constant".into());
        }
        let mutable_reference_return = matches!(
            return_ty.kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        );
        let escape = if mutable_reference_return {
            // A mutable reference is provenance, not a representable Blood
            // value. Evaluate the provenance indices while the machine locals
            // are still in scope and return them through the internal protocol;
            // the caller binds the pair and reconstructs the view outside.
            let shape = self.alias_shapes.borrow().get(&mir::RETURN_PLACE).cloned();
            if let Some(MirShape::MutSliceAddress { start, end, .. }) = shape {
                format!("(({start}), ({end}))")
            } else {
                "()".into()
            }
        } else if self.lower.program.types.is_copy(return_data) || return_data.is_unit() {
            result_name.clone()
        } else {
            // A clone, not a move: the machine loop reassigns the slot, so
            // Blood cannot prove single ownership of the variable.
            format!("{result_name}.clone()")
        };
        // With the no-reentry proof above, the entry arm is lifted out of
        // the dispatch loop: its statements are the loop prelude, executed
        // once in the same order at the same program point. The arm text
        // is self-generated with a fixed wrapper, so the extraction is
        // exact; a mismatch leaves the arm inside the loop unchanged.
        if separate_entry
            && arms.first().is_some_and(|arm| arm.starts_with("if baMbb == 0u32 {\n"))
        {
            let arm = arms.remove(0);
            let inner = arm
                .strip_prefix("if baMbb == 0u32 {\n")
                .and_then(|rest| rest.strip_suffix("\n}"));
            if let inner_text @ Some(_) = inner {
                prelude.extend(
                    inner_text
                        .unwrap()
                        .lines()
                        .map(str::to_string)
                        .collect::<Vec<_>>(),
                );
            } else {
                arms.insert(0, arm);
            }
        }
        let machine = format!(
            "while baMbb != 4294967295u32 {{
{}
}}
{escape}",
            arms.join(
                "
else "
            )
        );
        let mut all = declarations;
        all.extend(std::mem::take(&mut self.mutable_view_declarations));
        all.push("let baMbb: u32 = 0u32".to_string());
        all.extend(prelude);
        all.push(machine);
        Ok(block(&all))
    }

    // On unwind a getter's first consumer may release its cloned snapshot.
    // The original stays borrowed throughout the call, so this cannot be
    // the final release. Only the verified structural clone qualifies.
    fn cloned_getter_input(&self, place: mir::Place<'tcx>, ty: Ty<'tcx>) -> bool {
        let Some(local) = place.as_local() else { return false };
        if self.depth != 1 || self.body.arg_count != 1 || self.assignments(local) != 1 {
            return false;
        }
        let input = self.body.args_iter().next().unwrap();
        if self.assignments(input) != 1 {
            return false;
        }
        // MIR may move the argument into a temporary before allocating
        // the other fields of the result.
        if local != input && !self.body.basic_blocks.iter().any(|block| {
            block.statements.iter().any(|statement| {
                let mir::StatementKind::Assign(assign) = &statement.kind else { return false };
                assign.0.as_local() == Some(local)
                    && matches!(&assign.1, mir::Rvalue::Use(mir::Operand::Move(src), ..)
                        if src.as_local() == Some(input))
            })
        }) {
            return false;
        }
        let tcx = self.tcx();
        self.lower.program.functions[&self.lower.key].getter_transforms.values().any(|transform| {
            let [(clone, _, snapshot), (consumer, _, _), ..] = transform.steps.as_slice() else {
                return false;
            };
            Some(*clone) == tcx.lang_items().clone_fn()
                && *consumer == self.body.source.def_id()
                && *snapshot == ty
                && transform.borrowed.peel_refs() == ty
        })
    }

    fn closure_operand(
        &self,
        operand: &mir::Operand<'tcx>,
    ) -> Option<(
        rustc_span::def_id::DefId,
        ty::GenericArgsRef<'tcx>,
        Vec<MirValue<'tcx>>,
    )> {
        if let mir::Operand::Move(_) | mir::Operand::Copy(_) = operand {
            let mut operand_ty = self.place_ty_of(operand);
            for _ in 0..8 {
                match operand_ty.kind() {
                    ty::Ref(_, inner, _) => operand_ty = *inner,
                    ty::Closure(closure_id, closure_args)
                        if self.zst_transparent_captures(closure_args).is_some() =>
                    {
                        return Some((
                            *closure_id,
                            *closure_args,
                            self.zst_transparent_captures(closure_args).unwrap_or_default(),
                        ));
                    }
                    _ => break,
                }
            }
        }
        match operand {
            mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                if !place.projection.is_empty() {
                    return None;
                }
                let mut local = place.local;
                for _ in 0..16 {
                    if let Some((id, args, captures)) = self.closures.borrow().get(&local).cloned() {
                        return Some((id, args, captures));
                    }
                    let next = self.closure_refs.borrow().get(&local).copied()?;
                    if next == local {
                        return None;
                    }
                    local = next;
                }
                None
            }
            mir::Operand::Constant(constant) => {
                let constant_ty = self.instantiate_ty(constant.const_.ty());
                let ty::Closure(closure_id, closure_args) = constant_ty.kind() else {
                    return None;
                };
                self.zst_transparent_captures(closure_args)
                    .map(|captures| (*closure_id, *closure_args, captures))
            }
            mir::Operand::RuntimeChecks(_) => None,
        }
    }

    fn closure_mutates_captures(&self, body: &mir::Body<'tcx>) -> bool {
        body.basic_blocks.iter().any(|data| {
            data.statements.iter().any(|statement| {
                let mir::StatementKind::Assign(assign) = &statement.kind else {
                    return false;
                };
                let (dest, rvalue) = &**assign;
                if dest.local == mir::Local::from_usize(1) && !dest.projection.is_empty() {
                    return true;
                }
                matches!(
                    rvalue,
                    mir::Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
                        if place.local == mir::Local::from_usize(1)
                )
            })
        })
    }

    // Evaluate a closure invocation as a nested machine: the environment is
    // the first local with the captures as its shape, the call arguments are
    // ordinary machine inputs from local two onwards.
    fn eval_closure_call(
        &mut self,
        id: rustc_span::def_id::DefId,
        closure_args: ty::GenericArgsRef<'tcx>,
        captures: Vec<MirValue<'tcx>>,
        call_args: Vec<MirValue<'tcx>>,
    ) -> Result<String, String> {
        if !self.tcx().is_mir_available(id) || self.depth >= 7 {
            return Err("machine closure depth".into());
        }
        let body = self.tcx().optimized_mir(id);
        if body.arg_count != call_args.len() + 1 {
            return Err(format!(
                "machine closure arity {} {}",
                body.arg_count,
                call_args.len()
            ));
        }
        if self.closure_mutates_captures(body)
            && (captures.is_empty()
                || !captures.iter().all(|capture| matches!(capture.shape, MirShape::ScalarCapture)))
        {
            return Err("machine closure mutates captures".into());
        }
        let raw_env = body.local_decls[mir::Local::from_usize(1)].ty;
        let env_ty = self.normalize_ty(
            ty::EarlyBinder::bind(self.tcx(), raw_env)
                .instantiate(self.tcx(), closure_args)
                .skip_normalization(),
        );
        let mut env: HashMap<mir::Local, MirValue<'tcx>> = HashMap::new();
        let mut nested_closure_inputs = Vec::new();
        let mut nested_mutable_inputs = Vec::new();
        env.insert(
            mir::Local::from_usize(1),
            MirValue {
                text: "machine closure environment".into(),
                ty: env_ty,
                shape: MirShape::Adt {
                    variant: rustc_abi::VariantIdx::ZERO,
                    fields: captures,
                },
            },
        );
        let mut declarations = Vec::new();
        for (index, input) in call_args.into_iter().enumerate() {
            let local = mir::Local::from_usize(index + 2);
            // The parameter type comes from the closure body itself, in the
            // closure's own instantiation.
            let raw_ty = body.local_decls[local].ty;
            let input_ty = self.normalize_ty(
                ty::EarlyBinder::bind(self.tcx(), raw_ty)
                    .instantiate(self.tcx(), closure_args)
                    .skip_normalization(),
            );
            if matches!(input_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                if !matches!(input.shape, MirShape::MutablePlace) {
                    return Err("machine closure mutable input is not a stable place".into());
                }
                nested_mutable_inputs.push((local, input.text.clone()));
                continue;
            }
            if let MirShape::Closure(id, args, captures) = input.shape {
                nested_closure_inputs.push((local, id, args, captures));
                continue;
            }
            let name = format!("baMa{}x{}", self.depth + 1, local.as_usize());
            let rendered = self.machine_local_type(input_ty)?;
            let input_text = if input.ty == input_ty {
                input.text
            } else {
                return Err("machine closure input type".into());
            };
            declarations.push(format!("let {name}: {rendered} = {input_text}"));
            env.insert(
                local,
                MirValue {
                    text: name,
                    ty: input_ty,
                    shape: MirShape::Plain,
                },
            );
        }
        // The closure body instantiates with its own generic arguments.
        let mut nested = MirInline {
            lower: self.lower,
            body,
            args: closure_args,
            depth: self.depth + 1,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: true,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        for (local, target) in nested_mutable_inputs {
            nested.aliases.borrow_mut().insert(local, target);
        }
        for (local, id, args, captures) in nested_closure_inputs {
            nested
                .closures
                .borrow_mut()
                .insert(local, (id, args, captures));
        }
        nested.eval_machine_seeded(env, declarations, None)
    }

    // Constructors of the canonical shared slice iterator state. These are
    // pure enough for structured evaluation as well as machine evaluation.
    fn standard_slice_constructor(
        &self,
        id: rustc_span::def_id::DefId,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> bool {
        if inputs.len() != 1
            || !matches!(
                self.tcx().crate_name(id.krate).as_str(),
                "alloc" | "core" | "std"
            )
        {
            return false;
        }
        let method_symbol = self.tcx().item_name(id);
        let method_name = method_symbol.as_str();
        if method_name == "iter" {
            return self
                .lower
                .program
                .types
                .standard_slice_iter_constructor(id, dest_ty);
        }
        method_name == "enumerate"
            && self
                .tcx()
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx().is_lang_item(tr, LangItem::Iterator))
            && self
                .lower
                .program
                .types
                .enumerate_slice_iter_element(dest_ty)
                .is_some()
    }

    // Terminal operations must come from the standard iterator traits, not
    // from an unrelated inherent method that happens to share their name.
    fn standard_iterator_terminal(&self, id: rustc_span::def_id::DefId, method: &str) -> bool {
        let Some(owner) = self.tcx().trait_of_assoc(id) else {
            return false;
        };
        match method {
            "next" | "size_hint" | "count" => self.tcx().is_lang_item(owner, LangItem::Iterator),
            "next_back" => {
                self.tcx().crate_name(owner.krate).as_str() == "core"
                    && self.tcx().item_name(owner).as_str() == "DoubleEndedIterator"
            }
            _ => false,
        }
    }

    // A call inside the machine: std operations already translated by the HIR
    // lowering are reused through the same paths; other bodies recurse into
    // the inline or machine evaluation.
    fn constructor_path(type_name: &str) -> String {
        let mut spaced = type_name.to_owned();
        while spaced.contains(">>") {
            spaced = spaced.replace(">>", "> >");
        }
        if spaced.ends_with('>') {
            format!("({spaced})")
        } else {
            spaced
        }
    }

    // Transparent shared data and Vec values already have the pointee/slice
    // representation in Blood. Their standard Deref impls are identities;
    // lowering pointer machinery would expose storage details.
    fn transparent_handle_deref(
        &self,
        id: rustc_span::def_id::DefId,
        nested_args: ty::GenericArgsRef<'tcx>,
        inputs: &[MirValue<'tcx>],
        result_ty: Ty<'tcx>,
    ) -> Option<MirValue<'tcx>> {
        let tcx = self.tcx();
        let deref = tcx.lang_items().deref_trait()?;
        if inputs.len() != 1 || tcx.trait_of_assoc(id) != Some(deref) {
            return None;
        }
        let owner = nested_args.types().next()?;
        if inputs[0].ty.peel_refs() != owner {
            return None;
        }
        let transparent_handle = self
            .lower
            .program
            .types
            .shared_handle_target(owner)
            .is_some_and(|target| {
                self.lower.program.types.shared_handle_data(owner)
                    || target.ty_adt_def().is_some_and(|def| {
                        self.lower.program.types.views.contains_key(&def.did())
                            && !self.lower.program.types.names.contains_key(&def.did())
                    })
            });
        let vec = matches!(owner.kind(), ty::Adt(def, args)
            if self.tcx().is_diagnostic_item(rustc_span::sym::Vec, def.did())
                && self.lower.program.types.global_allocator(args));
        if !transparent_handle && !vec {
            return None;
        }
        Some(MirValue {
            ty: result_ty,
            ..inputs[0].clone()
        })
    }

    // Exact `next` step of a materialized integer `Range`. The Range type is
    // a rustc lang item and its state is the half-open `(start, end)`
    // representation used throughout this translator. This avoids entering the
    // unsafe Step fast path while preserving the observable emptiness and
    // advancement semantics for every defined input.
    fn machine_range_next(
        &mut self,
        method: rustc_span::def_id::DefId,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let is_next = self
            .tcx()
            .opt_associated_item(method)
            .and_then(|item| item.trait_item_def_id())
            .is_some_and(|item| self.tcx().is_lang_item(item, LangItem::IteratorNext));
        if !is_next || inputs.len() != 1 {
            return Ok(None);
        }
        let receiver_ty = inputs[0].ty.peel_refs();
        if !self.lower.program.types.integer_range(receiver_ty) {
            return Ok(None);
        }
        if !matches!(inputs[0].shape, MirShape::MutablePlace) {
            return Err("machine range next receiver is not a stable place".into());
        }
        let ty::Adt(_, range_args) = receiver_ty.kind() else {
            return Err("machine range next shape".into());
        };
        let item_ty = range_args.type_at(0);
        let Some(option_def) = dest_ty.ty_adt_def() else {
            return Err("machine range next output".into());
        };
        if !self.tcx().is_lang_item(option_def.did(), LangItem::Option) {
            return Err("machine range next output type".into());
        }
        let ty::Adt(_, option_args) = dest_ty.kind() else {
            return Err("machine range next option".into());
        };
        if option_args.type_at(0) != item_ty {
            return Err("machine range next item type".into());
        }
        let place = inputs[0].text.clone();
        let bound = self.lower.ty(item_ty)?;
        let output = self.lower.ty(dest_ty)?;
        let old = format!("baRangeNext{}x{}", self.depth, inputs.len());
        let text = format!(
            "{{ let {old}: {bound} = ({place}).0
if {old} < ({place}).1 {{
({place}).0 += 1
{output}.Some({old})
}} else {{
{output}.None
}} }}"
        );
        Ok(Some(MirValue {
            text,
            ty: dest_ty,
            shape: MirShape::Plain,
        }))
    }

    // Numeric states of the standard range adapters are owned, inert cursors.
    // Chain's Option fields are part of the iterator state, so copying the
    // active cursor out, advancing it, and writing the reconstructed Option
    // back is exactly `and_then_or_clear`: the primary side is cleared only
    // after it is observed exhausted, while the secondary side is not fused.
    // Rev swaps the direction of the inner double-ended cursor. Only unsigned
    // integer ranges are leaves; other iterators remain for the generic MIR
    // machinery or conservative rejection.
    fn numeric_chain_item(&self, ty: Ty<'tcx>, depth: usize) -> Option<Ty<'tcx>> {
        if depth > 8 {
            return None;
        }
        if self.lower.program.types.integer_range(ty) {
            let ty::Adt(_, args) = ty.kind() else { return None };
            let item = args.type_at(0);
            return matches!(item.kind(), ty::Uint(_)).then_some(item);
        }
        let ty::Adt(_, args) = ty.kind() else { return None };
        match crate::types::std_iter_adaptor(self.tcx(), ty)? {
            "rev" | "cycle" => self.numeric_chain_item(args.type_at(0), depth + 1),
            "chain" => {
                let left = self.numeric_chain_item(args.type_at(0), depth + 1)?;
                let right = self.numeric_chain_item(args.type_at(1), depth + 1)?;
                (left == right).then_some(left)
            }
            _ => None,
        }
    }

    fn numeric_chain_step(
        &mut self,
        ty: Ty<'tcx>,
        place: &str,
        back: bool,
        depth: usize,
    ) -> Result<Option<String>, String> {
        if depth > 8 {
            return Ok(None);
        }
        let Some(item_ty) = self.numeric_chain_item(ty, depth) else {
            return Ok(None);
        };
        let item = self.lower.ty(item_ty)?;
        if self.lower.program.types.integer_range(ty) {
            let value = format!("baMachineRangeValue{}x{}", self.depth, depth);
            let step = if back {
                format!(
                    "if {place}.0 >= {place}.1 {{ Option<{item}>.None }} else {{ {place}.1 -= 1\n    Option<{item}>.Some({place}.1) }}"
                )
            } else {
                format!(
                    "if {place}.0 >= {place}.1 {{ Option<{item}>.None }} else {{ let {value}: {item} = {place}.0\n    {place}.0 += 1\n    Option<{item}>.Some({value}) }}"
                )
            };
            return Ok(Some(step));
        }
        let ty::Adt(_, args) = ty.kind() else { return Ok(None) };
        match crate::types::std_iter_adaptor(self.tcx(), ty) {
            Some("rev") => self.numeric_chain_step(
                args.type_at(0),
                &format!("({place}).iter"),
                !back,
                depth + 1,
            ),
            Some("chain") => {
                let (primary, secondary) = if back { ("b", "a") } else { ("a", "b") };
                let primary_ty = args.type_at(usize::from(back));
                let secondary_ty = args.type_at(usize::from(!back));
                let primary_rendered = self.lower.ty(primary_ty)?;
                let secondary_rendered = self.lower.ty(secondary_ty)?;
                let primary_option = Self::constructor_path(&format!("Option<{primary_rendered}>"));
                let secondary_option = Self::constructor_path(&format!("Option<{secondary_rendered}>"));
                let n = format!("{}x{}", self.depth, depth);
                let out = format!("baChainOut{n}");
                let primary_state = format!("baChainPrimary{n}");
                let primary_input = format!("baChainPrimaryInput{n}");
                let primary_result = format!("baChainPrimaryResult{n}");
                let secondary_state = format!("baChainSecondary{n}");
                let secondary_input = format!("baChainSecondaryInput{n}");
                let secondary_result = format!("baChainSecondaryResult{n}");
                let Some(primary_step) = self.numeric_chain_step(
                    primary_ty,
                    &primary_state,
                    back,
                    depth + 1,
                )? else {
                    return Ok(None);
                };
                let Some(secondary_step) = self.numeric_chain_step(
                    secondary_ty,
                    &secondary_state,
                    back,
                    depth + 1,
                )? else {
                    return Ok(None);
                };
                Ok(Some(format!(
                    "{{ let {out}: Option<{item}> = .None
match ({place}).{primary} {{
  .Some({primary_input}) => {{
    let {primary_state}: {primary_rendered} = {primary_input}
    let {primary_result}: Option<{item}> = {primary_step}
    ({place}).{primary} = (match {primary_result} {{ .Some(_) => {primary_option}.Some({primary_state}), .None => {primary_option}.None }})
    {out} = {primary_result}
  }}
  .None => {{}}
}}
if (match {out} {{ .None => (0i64), .Some(_) => (1i64) }}) == (0i64) {{
  match ({place}).{secondary} {{
    .Some({secondary_input}) => {{
      let {secondary_state}: {secondary_rendered} = {secondary_input}
      let {secondary_result}: Option<{item}> = {secondary_step}
      ({place}).{secondary} = {secondary_option}.Some({secondary_state})
      {out} = {secondary_result}
    }}
    .None => {{}}
  }}
}}
{out} }}"
                )))
            }
            _ => Ok(None),
        }
    }

    // Intercept the concrete standard adapter `next` implementation before
    // entering its MIR. This is not a user-shape match: the receiver type
    // itself is core::iter::Chain/Rev and the leaf operation is the lang-item
    // integer Range step. The generated state transitions are the exact std
    // implementations cited above.
    fn machine_numeric_chain_next(
        &mut self,
        method: rustc_span::def_id::DefId,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let is_next = self
            .tcx()
            .opt_associated_item(method)
            .and_then(|item| item.trait_item_def_id())
            .is_some_and(|item| self.tcx().is_lang_item(item, LangItem::IteratorNext));
        if !is_next || inputs.len() != 1 {
            return Ok(None);
        }
        let receiver_ty = inputs[0].ty.peel_refs();
        let Some(item_ty) = self.numeric_chain_item(receiver_ty, 0) else {
            return Ok(None);
        };
        if self.lower.program.types.integer_range(receiver_ty) {
            return Ok(None);
        }
        if !matches!(inputs[0].shape, MirShape::MutablePlace) {
            return Err("machine numeric chain receiver is not a stable place".into());
        }
        let Some(option_def) = dest_ty.ty_adt_def() else {
            return Err("machine numeric chain output".into());
        };
        if !self.tcx().is_lang_item(option_def.did(), LangItem::Option) {
            return Err("machine numeric chain output type".into());
        }
        let ty::Adt(_, option_args) = dest_ty.kind() else {
            return Err("machine numeric chain option".into());
        };
        if option_args.type_at(0) != item_ty {
            return Err("machine numeric chain item type".into());
        }
        let Some(text) = self.numeric_chain_step(receiver_ty, &inputs[0].text, false, 0)? else {
            return Ok(None);
        };
        Ok(Some(MirValue {
            text,
            ty: dest_ty,
            shape: MirShape::Plain,
        }))
    }

    // vec::IntoIter is represented as the remaining backing Vec. Removing
    // index zero therefore yields exactly the next remaining element and the
    // new state is exactly the remaining sequence. This is restricted to
    // Copy payloads so the positional move cannot change drop order or copy
    // a value with ownership semantics.
    fn machine_vec_into_iter_next(
        &mut self,
        method: rustc_span::def_id::DefId,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let is_next = self
            .tcx()
            .opt_associated_item(method)
            .and_then(|item| item.trait_item_def_id())
            .is_some_and(|item| self.tcx().is_lang_item(item, LangItem::IteratorNext));
        if !is_next || inputs.len() != 1 {
            return Ok(None);
        }
        let receiver_ty = inputs[0].ty.peel_refs();
        let Some(item_ty) = self.lower.program.types.vec_into_iter_item(receiver_ty) else {
            return Ok(None);
        };
        if !self.lower.program.types.is_copy(item_ty)
            || item_ty.walk().any(|part| {
                part.as_type().is_some_and(|part| {
                    matches!(part.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..))
                })
            })
        {
            return Ok(None);
        }
        if !matches!(inputs[0].shape, MirShape::MutablePlace) {
            return Err("machine vec cursor receiver is not a stable place".into());
        }
        let Some(option_def) = dest_ty.ty_adt_def() else {
            return Err("machine vec cursor output".into());
        };
        if !self.tcx().is_lang_item(option_def.did(), LangItem::Option) {
            return Err("machine vec cursor output type".into());
        }
        let ty::Adt(_, option_args) = dest_ty.kind() else {
            return Err("machine vec cursor option".into());
        };
        if option_args.type_at(0) != item_ty {
            return Err("machine vec cursor item type".into());
        }
        let place = inputs[0].text.clone();
        let item = self.lower.ty(item_ty)?;
        let output = self.lower.ty(dest_ty)?;
        let value = format!("baVecCursor{}x{}", self.depth, inputs.len());
        let text = format!(
            "if {place}.len() == 0 {{ {output}.None }} else {{ let {value}: {item} = match (try {place}.remove(0)) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}
{output}.Some({value}) }}"
        );
        Ok(Some(MirValue {
            text,
            ty: dest_ty,
            shape: MirShape::Plain,
        }))
    }

    // Copy alone does not make Clone inert. For a projected repeat
    // element require a bound on that exact projection whose entire
    // implementation set consists of primitive numbers.
    fn numeric_projection(&self, item: DefId) -> bool {
        let tcx = self.tcx();
        let args = ty::GenericArgs::identity_for_item(tcx, item);
        tcx.explicit_item_bounds(item)
            .iter_instantiated_copied(tcx, args)
            .filter_map(|bound| bound.skip_norm_wip().0.as_trait_clause())
            .any(|clause| {
                let bound = clause.skip_binder();
                if !matches!(bound.self_ty().kind(), ty::Alias(_, alias)
                    if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == item))
                {
                    return false;
                }
                let mut impls = tcx.all_impls(bound.def_id()).peekable();
                impls.peek().is_some() && impls.all(|imp| {
                    tcx.type_of(imp).instantiate_identity().skip_normalization().is_numeric()
                })
            })
    }

    // Generic channel views can carry element offsets, but no alignment
    // proof is available to lower pointer casts until monomorphization.
    fn mutable_element_alignment(&self, element: Ty<'tcx>) -> Result<Option<u64>, String> {
        if matches!(element.kind(), ty::Param(_))
            && self.tcx().type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx(), self.lower.id), element,
            )
        {
            return Ok(None);
        }
        if let ty::Alias(_, alias) = element.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && self.numeric_projection(def_id)
        {
            return Ok(None);
        }
        if !element.is_primitive() || wide_int(element) || element.is_str() {
            return Err("machine mutable slice element".into());
        }
        let layout = self.tcx()
            .layout_of(ty::TypingEnv::fully_monomorphized().as_query_input(element))
            .map_err(|_| "machine mutable slice element layout")?;
        Ok(Some(layout.align.abi.bytes()))
    }

    fn mutable_slice_base(
        &self,
        input: &MirValue<'tcx>,
    ) -> Result<(Ty<'tcx>, Option<u64>, String, String), String> {
        let ty::Slice(raw_element) = *input.ty.peel_refs().kind() else {
            return Err("machine mutable slice receiver".into());
        };
        let element = self.normalize_ty(raw_element);
        let align = self.mutable_element_alignment(element)?;
        let (start, end) = match &input.shape {
            MirShape::MutSliceAddress { element: existing, start, end, .. }
                if *existing == element =>
            {
                (start.clone(), end.clone())
            }
            MirShape::MutablePlace => ("0u64".into(), format!("{}.len()", input.text)),
            _ => return Err("machine mutable slice provenance".into()),
        };
        Ok((element, align, start, end))
    }

    fn integer_range_bounds(&self, value: &MirValue<'tcx>) -> Option<(String, String)> {
        if !self.lower.program.types.integer_range(value.ty) {
            return None;
        }
        if let MirShape::Adt { fields, .. } = &value.shape
            && let [start, end, ..] = fields.as_slice()
        {
            return Some((start.text.clone(), end.text.clone()));
        }
        Some((format!("({}).0", value.text), format!("({}).1", value.text)))
    }

    fn mutable_slice_constructor(
        &mut self,
        id: rustc_span::def_id::DefId,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        if let [input] = inputs
            && self.lower.inherent_slice_method(id, &["as_mut_ptr"])
            && matches!(input.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && matches!(dest_ty.kind(), ty::RawPtr(_, hir::Mutability::Mut))
        {
            let (element, align, start, end) = self.mutable_slice_base(input)?;
            if align.is_none() || !matches!(dest_ty.kind(), ty::RawPtr(inner, hir::Mutability::Mut) if *inner == element) {
                return Err("machine mutable slice pointer type".into());
            }
            return Ok(Some(MirValue {
                text: input.text.clone(),
                ty: dest_ty,
                shape: MirShape::MutSliceAddress {
                    element,
                    projection: None,
                    align,
                    start,
                    end,
                    setup: None,
                },
            }));
        }
        // Vec's standard DerefMut is exactly a whole-buffer mutable slice.
        // The element order and length are part of the Vec representation;
        // custom containers do not participate because the implementor type
        // itself is the rustc Vec diagnostic item.
        if let [input] = inputs
            && {
                let owner = self.tcx().trait_of_assoc(id).or_else(|| {
                    let imp = self.tcx().impl_of_assoc(id)?;
                    matches!(self.tcx().def_kind(imp), hir::def::DefKind::Impl { of_trait: true })
                        .then(|| self.tcx().impl_trait_ref(imp).instantiate_identity().skip_normalization().def_id)
                });
                owner.is_some_and(|tr| self.tcx().lang_items().deref_mut_trait() == Some(tr))
            }
            && matches!(input.shape, MirShape::MutablePlace)
            && let ty::Adt(def, args) = input.ty.peel_refs().kind()
            && self.tcx().is_diagnostic_item(sym::Vec, def.did())
            && self.lower.program.types.global_allocator(args)
            && let ty::Ref(_, out, hir::Mutability::Mut) = dest_ty.kind()
            && matches!(out.kind(), ty::Slice(element) if *element == args.type_at(0))
        {
            let element = self.normalize_ty(args.type_at(0));
            let align = self.mutable_element_alignment(element)?;
            return Ok(Some(MirValue {
                text: input.text.clone(),
                ty: dest_ty,
                shape: MirShape::MutSliceAddress {
                    element,
                    projection: None,
                    align,
                    start: "0u64".into(),
                    end: format!("{}.len()", input.text),
                    setup: None,
                },
            }));
        }

        // An unchecked mutable subrange has the same contiguous provenance as
        // its receiver. Invalid indices are already UB in Rust, so retaining
        // the range bounds for the eventual checked write is a sound trap
        // refinement while every valid input is exact.
        if let [input, index] = inputs
            && self.lower.inherent_slice_method(id, &["get_unchecked_mut"])
            && let ty::Ref(_, out, hir::Mutability::Mut) = dest_ty.kind()
            && matches!(out.kind(), ty::Slice(_))
        {
            let (element, align, base_start, _base_end) = self.mutable_slice_base(input)?;
            if !matches!(out.kind(), ty::Slice(out_element) if *out_element == element) {
                return Err("machine unchecked mutable slice type".into());
            }
            let ty::Adt(range_def, range_args) = index.ty.kind() else {
                return Err("machine unchecked mutable index".into());
            };
            if !self.tcx().is_lang_item(range_def.did(), LangItem::Range)
                || range_args.type_at(0) != self.tcx().types.usize
            {
                return Err("machine unchecked mutable index".into());
            }
            let Some((range_start, range_end)) = self.integer_range_bounds(index) else {
                return Err("machine unchecked mutable range".into());
            };
            let add = |left: String, right: String| {
                if left == "0u64" { right } else { format!("({left} + {right})") }
            };
            return Ok(Some(MirValue {
                text: input.text.clone(),
                ty: dest_ty,
                shape: MirShape::MutSliceAddress {
                    element,
                    projection: None,
                    align,
                    start: add(base_start.clone(), range_start),
                    end: add(base_start, range_end),
                    setup: None,
                },
            }));
        }

        // Checked slice IndexMut over a half-open usize range is the same
        // contiguous provenance after its two bounds tests. Keep those tests
        // in the constructor setup so a failure traps at the Rust program
        // point, before any later write through the view.
        if let [input, index] = inputs
            && {
                let owner = self.tcx().trait_of_assoc(id).or_else(|| {
                    let imp = self.tcx().impl_of_assoc(id)?;
                    matches!(self.tcx().def_kind(imp), hir::def::DefKind::Impl { of_trait: true })
                        .then(|| self.tcx().impl_trait_ref(imp).instantiate_identity().skip_normalization().def_id)
                });
                owner.is_some_and(|owner| self.tcx().is_lang_item(owner, LangItem::IndexMut))
            }
            && let ty::Ref(_, out, hir::Mutability::Mut) = dest_ty.kind()
            && matches!(out.kind(), ty::Slice(_))
        {
            let (element, align, base_start, base_end) = self.mutable_slice_base(input)?;
            if !matches!(out.kind(), ty::Slice(out_element) if *out_element == element) {
                return Err("machine checked mutable slice type".into());
            }
            let ty::Adt(range_def, range_args) = index.ty.kind() else {
                return Err("machine checked mutable index".into());
            };
            if !self.tcx().is_lang_item(range_def.did(), LangItem::Range)
                || range_args.type_at(0) != self.tcx().types.usize
            {
                return Err("machine checked mutable index".into());
            }
            let Some((range_start, range_end)) = self.integer_range_bounds(index) else {
                return Err("machine checked mutable range".into());
            };
            let add = |left: String, right: String| {
                if left == "0u64" { right } else { format!("({left} + {right})") }
            };
            let receiver_len = format!("({base_end} - {base_start})");
            let setup = block(&[
                format!("assert {range_start} <= {range_end}"),
                format!("assert {range_end} <= {receiver_len}"),
                "()".into(),
            ]);
            return Ok(Some(MirValue {
                text: input.text.clone(),
                ty: dest_ty,
                shape: MirShape::MutSliceAddress {
                    element,
                    projection: None,
                    align,
                    start: add(base_start.clone(), range_start),
                    end: add(base_start, range_end),
                    setup: Some(setup),
                },
            }));
        }
        Ok(None)
    }

    // A trait can project a mutable slice into a mutable Self without
    // revealing its layout. Keep the projection and assignment as separate
    // witness operations so validation and mutation occur at their MIR sites.
    fn projected_mut_view(
        &mut self,
        method: DefId,
        args: ty::GenericArgsRef<'tcx>,
        inputs: &[MirValue<'tcx>],
        result: Ty<'tcx>,
    ) -> Result<Option<MirValue<'tcx>>, String> {
        let tcx = self.tcx();
        let [input] = inputs else { return Ok(None) };
        let MirShape::MutSliceAddress { element, start, end, projection: None, setup: None, .. } =
            &input.shape else { return Ok(None) };
        let ty::Ref(_, target, hir::Mutability::Mut) = *result.kind() else { return Ok(None) };
        if !matches!(target.kind(), ty::Param(_))
            && !matches!(target.kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { .. }))
        {
            return Ok(None);
        }
        let Some(owner) = tcx.trait_of_assoc(method) else { return Ok(None) };
        if self.lower.key.args.is_some()
            || args.types().collect::<Vec<_>>() != [target]
            || args.iter().any(|arg| arg.as_const().is_some())
            || !self.mir_trait_bound_proven(owner, target)
            || !tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.lower.id), target)
        {
            return Ok(None);
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([arg], ty::Ref(out, t, hir::Mutability::Mut))
                if t.is_param(0) && matches!(arg.kind(),
                    ty::Ref(region, slice, hir::Mutability::Mut)
                    if region == out && !region.is_static() && slice.is_slice()))
        {
            return Ok(None);
        }
        let witness = format!("BaView_{}_{}", trait_name(tcx, owner), ident(tcx.item_name(method)));
        let parameter = self.lower.ty(target)?;
        let view_args = tcx.mk_args(&[target.into(), (*element).into()]);
        self.lower.method_witnesses.push((rustc_span::Symbol::intern(&witness), view_args));
        // Copy alone permits borrowed handles. Callers cloning the backing
        // vector need independently writable channels as well.
        if element.has_non_region_param() {
            let storage = tcx.mk_args(&[(*element).into()]);
            self.lower.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
        }
        self.lower.program.types.witness_declarations.borrow_mut().insert(
            witness.clone(),
            format!("pub trait {witness}<T> {{
    fn prepare(mut data: [T], start: u64, end: u64, tag: Option<Self>) -> ()
    fn get(data: [T], start: u64, end: u64) -> Self
    fn put(mut data: [T], start: u64, end: u64, move value: Self) -> ()
}}"),
        );
        let setup = format!("{witness}.prepare(mut {}, {start}, {end}, Option<{parameter}>.None)", input.text);
        Ok(Some(MirValue {
            text: input.text.clone(),
            ty: result,
            shape: MirShape::MutSliceAddress {
                element: *element,
                align: None,
                projection: Some(witness),
                start: start.clone(),
                end: end.clone(),
                setup: Some(setup),
            },
        }))
    }

    fn repeated_vec(
        &mut self,
        inputs: &[MirValue<'tcx>],
        dest_ty: Ty<'tcx>,
    ) -> Result<MirValue<'tcx>, String> {
        let [element, count] = inputs else { return Err("vector repetition arguments".into()) };
        let ty = element.ty;
        let text = if matches!(ty.kind(), ty::Param(_))
            || self.lower.program.types.handwritten_clone_data(ty)
        {
            let owner = self.tcx().lang_items().clone_trait().ok_or("Clone trait")?;
            if !self.mir_trait_bound_proven(owner, ty) {
                return Err("vector repetition Clone".into());
            }
            self.lower.repeat_with_clone(
                ty, element.text.clone(), count.text.clone(),
                ["baMelemVal".into(), "baMelemLength".into(), "baMelemVec".into()],
            )?
        } else {
            if let ty::Alias(_, alias) = ty.kind()
                && let ty::AliasTyKind::Projection { def_id } = alias.kind
                && !self.numeric_projection(def_id)
            {
                return Err("machine projected repeat with observable Clone".into());
            }
            let vec_ty = self.lower.ty(dest_ty)?;
            let elem_ty = self.lower.ty(ty)?;
            format!(
                "{{ let baMelemVal: {elem_ty} = {}
let baMelemVec: {vec_ty} = []
while baMelemVec.len() < {} {{ baMelemVec.push(baMelemVal.clone()) }}
baMelemVec }}",
                element.text, count.text
            )
        };
        Ok(self.value(text, dest_ty))
    }

    fn machine_call(
        &mut self,
        id: rustc_span::def_id::DefId,
        nested_args: ty::GenericArgsRef<'tcx>,
        inputs: Vec<MirValue<'tcx>>,
        dest_ty: Ty<'tcx>,
        hoist: &[bool],
    ) -> Result<MirValue<'tcx>, String> {
        let (constructor_id, _) = self.lower.resolved(id, nested_args);
        if let Some(value) = self.mutable_slice_constructor(constructor_id, &inputs, dest_ty)? {
            return Ok(value);
        }
        if let Some(view) = self.projected_mut_view(id, nested_args, &inputs, dest_ty)? {
            return Ok(view);
        }
        let mutable_view_return = matches!(dest_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && inputs.iter().any(|input| matches!(input.shape, MirShape::MutSliceAddress { .. }))
            && inputs.iter().all(|input| {
                !Self::shape_has_address(&input.shape)
                    || matches!(input.shape, MirShape::MutSliceAddress { .. })
            });
        if inputs
            .iter()
            .any(|input| Self::shape_has_address(&input.shape))
            && !mutable_view_return
        {
            return Err("machine observable address call".into());
        }
        if let Some(value) = self.option_cursor_call(id, nested_args, &inputs, dest_ty)? {
            return Ok(value);
        }
        if let Some(value) = self.array_map_call(id, &inputs, dest_ty)? {
            return Ok(value);
        }
        // Both containers use a Blood Vec. Through the owned slice only
        // length and element data are visible, not the old spare capacity.
        if let [vector] = inputs.as_slice()
            && let ty::Adt(def, args) = vector.ty.kind()
            && self.tcx().is_diagnostic_item(sym::Vec, def.did())
            && id.krate == def.did().krate
            && self.tcx().trait_of_assoc(id).is_none()
            && self.tcx().item_name(id).as_str() == "into_boxed_slice"
            && self.lower.program.types.global_allocator(args)
            && let Some(slice) = self.boxed_slice(dest_ty)
            && matches!(slice.kind(), ty::Slice(element) if *element == args.type_at(0))
        {
            return Ok(self.value(vector.text.clone(), dest_ty));
        }
        if inputs.len() == 1
            && self
                .tcx()
                .is_diagnostic_item(rustc_span::Symbol::intern("option_unwrap"), id)
        {
            let Some(option_def) = inputs[0].ty.peel_refs().ty_adt_def() else {
                return Err("machine option unwrap receiver".into());
            };
            if !self.tcx().is_lang_item(option_def.did(), LangItem::Option) {
                return Err("machine option unwrap receiver type".into());
            }
            let ty::Adt(_, option_args) = inputs[0].ty.peel_refs().kind() else {
                return Err("machine option unwrap shape".into());
            };
            if option_args.type_at(0) != dest_ty || !self.machine_erased_copy(dest_ty, 0) {
                return Err("machine option unwrap payload".into());
            }
            let payload = format!("baMunwrap{}", self.depth);
            return Ok(MirValue {
                text: format!(
                    "match {} {{ .Some({payload}) => {payload}, .None => {{ assert false }} }}",
                    inputs[0].text
                ),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if let Some(value) = self.transparent_handle_deref(id, nested_args, &inputs, dest_ty) {
            return Ok(value);
        }
        if self.tcx().is_lang_item(id, LangItem::TryTraitBranch)
            && inputs.len() == 1
            && inputs[0]
                .ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx().is_lang_item(def.did(), LangItem::Option))
        {
            return Ok(MirValue {
                text: inputs[0].text.clone(),
                ty: dest_ty,
                shape: MirShape::ControlFlowOption,
            });
        }
        if self.tcx().is_lang_item(id, LangItem::TryTraitFromResidual)
            && dest_ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx().is_lang_item(def.did(), LangItem::Option))
        {
            let output = self.lower.ty(dest_ty)?;
            return Ok(MirValue {
                text: format!("{output}.None"),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if let Some(intrinsic) = self.tcx().intrinsic(id) {
            // Pure arithmetic intrinsics the optimiser substitutes for the
            // generic std wrappers: render the operation directly.
            let name = intrinsic.name.as_str();
            if name == "black_box"
                && let [input] = inputs.as_slice()
                && input.ty == dest_ty
            {
                // The intrinsic is an optimisation barrier only. Rust defines
                // its result as the same value; the barrier itself has no
                // runtime effect or ownership transformation.
                return Ok(MirValue {
                    text: input.text.clone(),
                    ty: dest_ty,
                    shape: input.shape.clone(),
                });
            }
            if name == "saturating_sub"
                && let [left, right] = inputs.as_slice()
                && left.ty == dest_ty
                && right.ty == dest_ty
                && matches!(dest_ty.kind(), ty::Uint(_))
                && !wide_int(dest_ty)
            {
                let suffix = self.lower.ty(dest_ty)?;
                let text = format!(
                    "(try ({}).checked_sub({})).ok().unwrap_or(0{suffix})",
                    left.text, right.text
                );
                return Ok(self.value(text, dest_ty));
            }
            if matches!(name, "integer_max" | "integer_min") && inputs.len() == 2 {
                let (x, y) = (&inputs[0], &inputs[1]);
                let comparison = if name == "integer_max" { ">" } else { "<" };
                return Ok(MirValue {
                    text: format!(
                        "if {} {comparison} {} {{ {} }} else {{ {} }}",
                        x.text, y.text, x.text, y.text
                    ),
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
            return Err(format!("machine intrinsic {}", intrinsic.name));
        }
        // Standard library calls reuse the verified std renderings instead of
        // copying internals: capacity is unobservable, views erase, lengths
        // and emptiness map to the same Blood operations.
        let path = self.tcx().def_path_str(id);
        let crate_is_std = matches!(
            self.tcx().crate_name(id.krate).as_str(),
            "alloc" | "core" | "std"
        );
        let method_symbol = self.tcx().item_name(id);
        let method_name = method_symbol.as_str();
        if Some(id) == self.tcx().get_diagnostic_item(rustc_span::Symbol::intern("str_chars"))
            && inputs.len() == 1
            && matches!(inputs[0].ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str())
        {
            return Ok(MirValue {
                text: format!("({}, 0u64)", inputs[0].text),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if inputs.is_empty()
            && method_name == "new"
            && self.lower.inherent_string_method(id)
        {
            return Ok(MirValue {
                text: "\"\"".into(),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if inputs.len() == 1
            && method_name == "next"
            && self.standard_iterator_terminal(id, method_name)
            && matches!(inputs[0].ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && inputs[0]
                .ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| Some(def.did()) == crate::types::str_chars_def(self.tcx()))
        {
            if !matches!(inputs[0].shape, MirShape::MutablePlace) {
                return Err("machine chars next receiver is not a stable place".into());
            }
            let output = self.lower.ty(dest_ty)?;
            self.lower.helper("baCharWidth");
            let base = inputs[0].text.clone();
            let scalar = format!("baMaCharScalar{}", self.depth);
            let text = format!(
                "if ({base}).1 >= ({base}).0.len() {{ {output}.None }} else {{ let {scalar}: u32 = std.text.scalar_at(({base}).0, ({base}).1)
        ({base}).1 += baCharWidth({scalar})
        {output}.Some({scalar}) }}"
            );
            return Ok(MirValue {
                text,
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if crate_is_std && inputs.len() == 1 {
            if self
                .lower
                .program
                .types
                .standard_slice_iter_constructor(id, dest_ty)
                && let Some(element) = self.lower.program.types.slice_iter_element(dest_ty)
            {
                if wide_int(element) || !self.lower.program.types.inert_snapshot_element(element) {
                    return Err("machine slice iterator element".into());
                }
                let element_ty = self.lower.ty(element)?;
                let data = format!("baMaSliceData{}", self.depth);
                let len = format!("baMaSliceLen{}", self.depth);
                let text = block(&[
                    format!(
                        "let {data}: Vec<{element_ty}> = ((({}).clone())[..]).to_vec()",
                        inputs[0].text
                    ),
                    format!("let {len}: u64 = {data}.len()"),
                    format!("({data}, (0u64, {len}))"),
                ]);
                return Ok(MirValue {
                    text,
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
            if method_name == "enumerate"
                && self
                    .lower
                    .program
                    .types
                    .enumerate_slice_iter_element(dest_ty)
                    .is_some()
            {
                let output = self.lower.ty(dest_ty)?;
                let count = MirValue {
                    text: "0u64".into(),
                    ty: self.tcx().types.u64,
                    shape: MirShape::Plain,
                };
                return Ok(MirValue {
                    text: format!("{output} {{ iter: {}, count: 0u64 }}", inputs[0].text),
                    ty: dest_ty,
                    shape: MirShape::Adt {
                        variant: rustc_abi::VariantIdx::ZERO,
                        fields: vec![inputs[0].clone(), count],
                    },
                });
            }
            let receiver_ty = inputs[0].ty.peel_refs();
            if let Some(element) = self.lower.program.types.slice_iter_element(receiver_ty)
                && matches!(method_name, "next" | "next_back" | "size_hint" | "count")
                && self.standard_iterator_terminal(id, method_name)
            {
                let base = inputs[0].text.clone();
                let start = format!("({base}).1.0");
                let end = format!("({base}).1.1");
                let read = |index: String| {
                    let read = format!("({base}).0[{index}]");
                    if self.lower.program.types.is_copy(element) {
                        read
                    } else {
                        format!("({read}).clone()")
                    }
                };
                let value = match method_name {
                    "size_hint" => {
                        let size = format!("baMaSliceSize{}", self.depth);
                        format!(
                            "{{ let {size}: u64 = if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}
({size}, Option<u64>.Some({size})) }}"
                        )
                    }
                    "count" => {
                        format!("if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}")
                    }
                    "next" | "next_back" => {
                        if !matches!(inputs[0].ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                            return Err("machine immutable slice iterator advance".into());
                        }
                        let output = self.lower.ty(dest_ty)?;
                        if method_name == "next" {
                            format!(
                                "if {start} >= {end} {{ {output}.None }} else {{ let baMaSliceValue{} = {}
{start} += 1
{output}.Some(baMaSliceValue{}) }}",
                                self.depth,
                                read(start.clone()),
                                self.depth
                            )
                        } else {
                            format!(
                                "if {start} >= {end} {{ {output}.None }} else {{ {end} -= 1
let baMaSliceValue{} = {}
{output}.Some(baMaSliceValue{}) }}",
                                self.depth,
                                read(end.clone()),
                                self.depth
                            )
                        }
                    }
                    _ => unreachable!(),
                };
                return Ok(MirValue {
                    text: value,
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
            if self
                .lower
                .program
                .types
                .enumerate_slice_iter_element(receiver_ty)
                .is_some()
                && matches!(method_name, "next" | "next_back" | "size_hint")
                && self.standard_iterator_terminal(id, method_name)
            {
                let base = inputs[0].text.clone();
                let iter = format!("({base}).iter");
                let count = format!("({base}).count");
                let value = match method_name {
                    "size_hint" => {
                        let remaining = format!("({iter}.1.1 - {iter}.1.0)");
                        format!(
                            "{{ let baMaSize{}: u64 = {remaining}\n({{ let baMaLow{}: u64 = baMaSize{}\nlet baMaHigh{}: Option<u64> = Option<u64>.Some(baMaSize{})\n(baMaLow{}, baMaHigh{}) }}) }}",
                            self.depth, self.depth, self.depth, self.depth, self.depth, self.depth, self.depth
                        )
                    }
                    "next" | "next_back" => {
                        if !matches!(inputs[0].ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                            return Err("machine immutable enumerate advance".into());
                        }
                        let output = self.lower.ty(dest_ty)?;
                        let n = format!("{}{}", method_name, self.depth);
                        if method_name == "next" {
                            format!(
                                "if {iter}.1.0 >= {iter}.1.1 {{ {output}.None }} else {{ let baMaValue{n} = ({iter}.0)[{iter}.1.0]\n{iter}.1.0 += 1\nlet baMaIndex{n}: u64 = {count}\n{count} += 1\n{output}.Some((baMaIndex{n}, baMaValue{n})) }}"
                            )
                        } else {
                            format!(
                                "if {iter}.1.0 >= {iter}.1.1 {{ {output}.None }} else {{ {iter}.1.1 -= 1\nlet baMaValue{n} = ({iter}.0)[{iter}.1.1]\nlet baMaIndex{n}: u64 = {count} + ({iter}.1.1 - {iter}.1.0)\n{output}.Some((baMaIndex{n}, baMaValue{n})) }}"
                            )
                        }
                    }
                    _ => unreachable!(),
                };
                return Ok(MirValue {
                    text: value,
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
        }
        if crate_is_std
            && method_name == "map"
            && inputs.len() == 2
            && let ty::Adt(option_def, option_args) = inputs[0].ty.kind()
            && self.tcx().is_lang_item(option_def.did(), LangItem::Option)
            && let MirShape::Closure(closure_id, closure_args, captures) = inputs[1].shape.clone()
        {
            let output = self.lower.ty(dest_ty)?;
            let binding = self.lower.unique_local(format!("baMirMap{}", self.depth));
            let input = MirValue {
                text: binding.clone(),
                ty: option_args.type_at(0),
                shape: MirShape::Plain,
            };
            let applied =
                self.eval_closure_call(closure_id, closure_args, captures, vec![input])?;
            return Ok(MirValue {
                text: format!(
                    "match {} {{ .Some({binding}) => {output}.Some({applied}), .None => {output}.None }}",
                    inputs[0].text
                ),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if crate_is_std
            && method_name == "copied"
            && inputs.len() == 1
            && inputs[0]
                .ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx().is_lang_item(def.did(), LangItem::Option))
        {
            return Ok(MirValue {
                text: inputs[0].text.clone(),
                ty: dest_ty,
                shape: MirShape::Plain,
            });
        }
        if crate_is_std
            && method_name == "get"
            && inputs.len() == 2
            && inputs[1].ty == self.tcx().types.usize
        {
            let element = match inputs[0].ty.peel_refs().kind() {
                ty::Slice(element) => *element,
                ty::Adt(vec_def, vec_args)
                    if self
                        .tcx()
                        .is_diagnostic_item(rustc_span::sym::Vec, vec_def.did()) =>
                {
                    vec_args.type_at(0)
                }
                _ => return Err("machine get receiver".into()),
            };
            let output_inner = dest_ty
                .ty_adt_def()
                .filter(|def| self.tcx().is_lang_item(def.did(), crate::LangItem::Option))
                .and_then(|_| match dest_ty.kind() {
                    ty::Adt(_, out_args) => Some(out_args.type_at(0).peel_refs()),
                    _ => None,
                });
            if output_inner == Some(element) {
                let output = self.lower.ty(dest_ty)?;
                let vec = inputs[0].text.clone();
                let index = inputs[1].text.clone();
                let read = format!("({vec})[{index}]");
                let read = if self.lower.program.types.is_copy(element) {
                    read
                } else {
                    if !self.lower.program.types.cloneable_data(element)
                        || self.lower.handwritten_clone(element)
                    {
                        return Err("machine shared index element".into());
                    }
                    format!("({read}).clone()")
                };
                return Ok(MirValue {
                    text: format!(
                        "if {index} < ({vec}).len() {{ {output}.Some({read}) }} else {{ {output}.None }}"
                    ),
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
        }
        if crate_is_std
            && method_name == "index"
            && inputs.len() == 2
            && inputs[1].ty == self.tcx().types.usize
        {
            let element = match inputs[0].ty.peel_refs().kind() {
                ty::Slice(element) => *element,
                ty::Adt(vec_def, _)
                    if self
                        .tcx()
                        .is_diagnostic_item(rustc_span::sym::Vec, vec_def.did()) =>
                {
                    match inputs[0].ty.peel_refs().kind() {
                        ty::Adt(_, vec_args) => vec_args.type_at(0),
                        _ => return Err("machine index receiver".into()),
                    }
                }
                _ => return Err("machine index receiver".into()),
            };
            if dest_ty.peel_refs() == element {
                let vec = inputs[0].text.clone();
                let index = inputs[1].text.clone();
                let read = format!("({vec})[{index}]");
                let read = if self.lower.program.types.is_copy(element) {
                    read
                } else {
                    if !self.lower.program.types.cloneable_data(element)
                        || self.lower.handwritten_clone(element)
                    {
                        return Err("machine shared index element".into());
                    }
                    format!("({read}).clone()")
                };
                return Ok(MirValue {
                    text: read,
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
        }
        if crate_is_std
            && method_name == "as_deref"
            && inputs.len() == 1
            && let ty::Adt(input_def, input_args) = inputs[0].ty.peel_refs().kind()
            && self
                .tcx()
                .is_lang_item(input_def.did(), crate::LangItem::Option)
            && let ty::Adt(output_def, output_args) = dest_ty.kind()
            && self
                .tcx()
                .is_lang_item(output_def.did(), crate::LangItem::Option)
        {
            let input_inner = input_args.type_at(0);
            let output_inner = output_args.type_at(0).peel_refs();
            if let Ok(input_rendered) = self.lower.ty(input_inner)
                && let Ok(output_rendered) = self.lower.ty(output_inner)
                && input_rendered == output_rendered
            {
                let text = if self.lower.program.types.is_copy(input_inner) {
                    inputs[0].text.clone()
                } else {
                    format!("({}).clone()", inputs[0].text)
                };
                return Ok(MirValue {
                    text,
                    ty: dest_ty,
                    shape: MirShape::Plain,
                });
            }
        }
        if crate_is_std {
            let terminal = path.rsplit("::").next().unwrap_or("");
            match (terminal, inputs.len()) {
                ("with_capacity" | "new", _) if path.contains("vec") => {
                    return Ok(MirValue {
                        text: "[]".into(),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("from_elem", 2) if crate::program::repeated_vec_element(self.tcx(), id, dest_ty)
                    == Some(inputs[0].ty) => return self.repeated_vec(&inputs, dest_ty),
                ("expect", 2) if path.contains("option") || path.contains("Option") => {
                    // None panics in Rust; the assert traps in Blood on the
                    // same inputs.
                    return Ok(MirValue {
                        text: format!(
                            "match {} {{ .Some(baMexpect) => baMexpect, .None => {{ assert false }} }}",
                            inputs[0].text
                        ),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("get", 2)
                    if self.tcx().trait_of_assoc(id).is_none()
                        && self.tcx().impl_of_assoc(id).is_some_and(|owner| {
                            self.tcx().type_of(owner).skip_binder().ty_adt_def()
                                == inputs[0].ty.peel_refs().ty_adt_def()
                        })
                        && self.lower.program.types.hash_map(inputs[0].ty.peel_refs()) =>
                {
                    let ty::Adt(_, map_args) = inputs[0].ty.peel_refs().kind() else {
                        return Err("machine hash get shape".into());
                    };
                    let key_ty = map_args.type_at(0);
                    let value_ty = map_args.type_at(1);
                    let key_render = self.machine_local_type(key_ty)?;
                    let input_render = self.machine_local_type(inputs[1].ty)?;
                    let env = self
                        .lower
                        .program
                        .types
                        .typing_env
                        .borrow()
                        .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
                    if key_render != input_render
                        || !self.lower.program.types.hash_key(key_ty)
                        || !value_ty.is_freeze(self.tcx(), env)
                        || !self.lower.program.types.cloneable_data(value_ty)
                        || self.lower.handwritten_clone(value_ty)
                    {
                        return Err("machine hash get value".into());
                    }
                    return Ok(MirValue {
                        text: format!(
                            "(try {}.get({})).ok()",
                            inputs[0].text, inputs[1].text
                        ),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("len", 1) => {
                    return Ok(MirValue {
                        text: format!("{}.len()", inputs[0].text),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("is_empty", 1) => {
                    return Ok(MirValue {
                        text: format!("{}.len() == 0", inputs[0].text),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("max", 2) | ("min", 2) => {
                    let comparison = if terminal == "max" { ">" } else { "<=" };
                    return Ok(MirValue {
                        text: format!(
                            "if {} {comparison} {} {{ {} }} else {{ {} }}",
                            inputs[0].text, inputs[1].text, inputs[0].text, inputs[1].text
                        ),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                (
                    "wrapping_add" | "wrapping_sub" | "wrapping_mul" | "saturating_add"
                    | "saturating_mul" | "wrapping_neg",
                    1..=2,
                ) => {
                    if terminal == "wrapping_neg" {
                        return Err(format!("machine std call {path}"));
                    }
                    return Ok(MirValue {
                        text: format!("{}.{}({})", inputs[0].text, terminal, inputs[1].text),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("checked_add" | "checked_sub" | "checked_mul", 2) => {
                    let wide = wide_int(inputs[0].ty.peel_refs())
                        && inputs[0].ty.peel_refs() == inputs[1].ty.peel_refs();
                    if wide && terminal == "checked_mul" {
                        let x = self.lower.unique_local("baWideMx".to_string());
                        let y = self.lower.unique_local("baWideMy".to_string());
                        let product = self.lower.unique_local("baWideMProduct".to_string());
                        let helper = if inputs[0].ty.peel_refs().is_signed() {
                            "baWideMulI128"
                        } else {
                            "baWideMulU128"
                        };
                        self.lower.helper(helper);
                        return Ok(MirValue {
                            text: format!(
                                "{{ let {x}: (u64, u64) = {}
let {y}: (u64, u64) = {}
let {product}: ((u64, u64), bool) = {helper}({x}, {y})
if {product}.1 {{ Option<(u64, u64)>.None }} else {{ Option<(u64, u64)>.Some({product}.0) }} }}",
                                inputs[0].text, inputs[1].text
                            ),
                            ty: dest_ty,
                            shape: MirShape::Plain,
                        });
                    }
                    if wide {
                        let x = self.lower.unique_local("baWideCx".to_string());
                        let y = self.lower.unique_local("baWideCy".to_string());
                        let low = self.lower.unique_local("baWideCLow".to_string());
                        let carry = self.lower.unique_local("baWideCCarry".to_string());
                        let high0 = self.lower.unique_local("baWideCHigh0".to_string());
                        let high = self.lower.unique_local("baWideCHigh".to_string());
                        let overflow = self.lower.unique_local("baWideCOverflow".to_string());
                        let signed = inputs[0].ty.peel_refs().is_signed();
                        let (combine, carry_test, overflow_test) = if terminal == "checked_add" {
                            (
                                format!("let {low}: u64 = {x}.0.wrapping_add({y}.0)"),
                                format!("let {carry}: u64 = if {low} < {x}.0 {{ 1u64 }} else {{ 0u64 }}"),
                                if signed {
                                    format!("let {overflow}: bool = (({x}.1 >> 63) == ({y}.1 >> 63)) && (({x}.1 >> 63) != ({high} >> 63))")
                                } else {
                                    format!("let {overflow}: bool = ({high0} < {x}.1) || ({carry} != 0 && {high0} == 18446744073709551615u64)")
                                },
                            )
                        } else {
                            (
                                format!("let {low}: u64 = {x}.0.wrapping_sub({y}.0)"),
                                format!("let {carry}: u64 = if {x}.0 < {y}.0 {{ 1u64 }} else {{ 0u64 }}"),
                                if signed {
                                    format!("let {overflow}: bool = (({x}.1 >> 63) != ({y}.1 >> 63)) && (({x}.1 >> 63) != ({high} >> 63))")
                                } else {
                                    format!("let {overflow}: bool = ({x}.1 < {y}.1) || ({carry} != 0 && {high0} == 0u64)")
                                },
                            )
                        };
                        let combine_high = if terminal == "checked_add" {
                            format!("let {high}: u64 = {high0}.wrapping_add({carry})")
                        } else {
                            format!("let {high}: u64 = {high0}.wrapping_sub({carry})")
                        };
                        let text = format!(
                            "{{ let {x}: (u64, u64) = {}
let {y}: (u64, u64) = {}
{combine}
{carry_test}
let {high0}: u64 = {x}.1.wrapping_{}({y}.1)
{combine_high}
{overflow_test}
if {overflow} {{ Option<(u64, u64)>.None }} else {{ Option<(u64, u64)>.Some(({low}, {high})) }} }}",
                            inputs[0].text,
                            inputs[1].text,
                            if terminal == "checked_add" { "add" } else { "sub" },
                        );
                        return Ok(MirValue {
                            text,
                            ty: dest_ty,
                            shape: MirShape::Plain,
                        });
                    }
                    return Ok(MirValue {
                        text: format!(
                            "(try {}.{}({})).ok()",
                            inputs[0].text, terminal, inputs[1].text
                        ),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                ("overflowing_add" | "overflowing_sub" | "overflowing_mul", 2) => {
                    let op = terminal.strip_prefix("overflowing_").unwrap_or("");
                    return Ok(MirValue {
                        text: format!(
                            "({}.wrapping_{op}({}), (try {}.checked_{op}({})).is_err())",
                            inputs[0].text, inputs[1].text, inputs[0].text, inputs[1].text
                        ),
                        ty: dest_ty,
                        shape: MirShape::Plain,
                    });
                }
                _ => {}
            }
        }
        if let Some(indexed) = self.mir_slice_index(id, &inputs, inputs.len() + self.depth)? {
            return Ok(indexed);
        }
        if let Some(operation) = self.mir_trait_operation(id, nested_args, &inputs, dest_ty)? {
            return Ok(operation);
        }
        let (resolved, resolved_args) = self.lower.resolved(id, nested_args);
        if let Some(next) = self.machine_numeric_chain_next(resolved, &inputs, dest_ty)? {
            return Ok(next);
        }
        if let Some(next) = self.machine_vec_into_iter_next(resolved, &inputs, dest_ty)? {
            return Ok(next);
        }
        if let Some(next) = self.machine_range_next(resolved, &inputs, dest_ty)? {
            return Ok(next);
        }
        // Local helpers can cross this boundary by value only. A reference
        // or a destructor requires the caller's normal alias and drop tracking.
        if resolved.is_local()
            && (!inputs.iter().all(|arg| arg.ty.is_numeric() || arg.ty.is_bool() || arg.ty.is_char())
                || !self.machine_erased_copy(dest_ty, 0))
        {
            return Err("machine local call with non-scalar inputs or non-copy result".into());
        }
        if !matches!(self.tcx().def_kind(resolved),
                hir::def::DefKind::Fn | hir::def::DefKind::AssocFn | hir::def::DefKind::Ctor(..))
            || !self.tcx().is_mir_available(resolved)
            || self
                .tcx()
                .fn_sig(resolved)
                .skip_binder()
                .safety()
                .is_unsafe()
            || self.depth >= 9
        {
            return Err(format!(
                "machine call {}",
                self.tcx().def_path_str(resolved)
            ));
        }
        if let Some(indexed) = self.mir_slice_index(resolved, &inputs, inputs.len() + self.depth)? {
            return Ok(indexed);
        }
        let body = self.tcx().optimized_mir(resolved);
        // Permit two extra levels of forwarding through newtypes, without
        // increasing the expansion fanout of the machine.
        if self.depth >= 7
            && body
                .basic_blocks
                .iter()
                .filter(|block| matches!(block.terminator().kind, mir::TerminatorKind::Call { .. }))
                .count() > 1
        {
            return Err("machine call expansion limit".into());
        }
        let nested_sound = self.emitted_sound_transitive();
        let mut nested = MirInline {
            lower: self.lower,
            body,
            args: resolved_args,
            depth: self.depth + 1,
            frame: MirInline::next_frame(),
            machine_emitted_sound: nested_sound,
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        let mut nested_env = HashMap::new();
        for (index, input) in inputs.iter().enumerate() {
            nested_env.insert(mir::Local::from_usize(index + 1), input.clone());
        }
        // Structured evaluation first; the machine handles cyclic bodies.
        let mut gas = 160;
        let mut nested_path = HashSet::new();
        if let Ok(value) = nested.eval_block(
            mir::BasicBlock::ZERO,
            nested_env.clone(),
            &mut gas,
            &mut nested_path,
        ) {
            return Ok(value);
        }
        let mut nested = MirInline {
            lower: self.lower,
            body,
            args: resolved_args,
            depth: self.depth + 1,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        nested.machine = true;
        // A mutable receiver is not a value in the erased representation.
        // When the nested body takes exactly one such receiver, bind its
        // first local to the caller place instead of copying the reference.
        // Other inputs remain ordinary machine values.
        let receiver_alias = inputs.first().is_some_and(|input| {
            matches!(input.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        }) && inputs[1..].iter().all(|input| {
            !matches!(input.ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        }) && nested.assignments(mir::Local::from_usize(1)) == 1;
        // A virtual receiver (closure-bearing adapter) cannot be aliased:
        // the alias table keys on text and its text is empty. It is seeded
        // as a shape-bearing environment value instead, so dissolution
        // consumers read the fieldwise structure.
        let virtual_receiver = inputs.first().is_some_and(|input| {
            input.text.is_empty()
                && matches!(input.shape, MirShape::Adt { .. } | MirShape::Tuple(_))
        });
        let text = if receiver_alias && virtual_receiver {
            nested.eval_machine_hoisted(inputs, hoist)?
        } else if receiver_alias {
            nested
                .aliases
                .borrow_mut()
                .insert(mir::Local::from_usize(1), inputs[0].text.clone());
            nested
                .alias_shapes
                .borrow_mut()
                .insert(mir::Local::from_usize(1), inputs[0].shape.clone());
            let mut seeded_env = HashMap::new();
            let mut declarations = Vec::new();
            for (index, input) in inputs.into_iter().enumerate().skip(1) {
                let local = mir::Local::from_usize(index + 1);
                if input.text.is_empty()
                    && matches!(input.shape, MirShape::Adt { .. } | MirShape::Tuple(_))
                {
                    seeded_env.insert(local, input);
                    continue;
                }
                let name = format!("baMa{}x{}", nested.depth, local.as_usize());
                let rendered = nested.machine_local_type(input.ty)?;
                let input_text = nested.machine_duplicated_text(&input)?;
                declarations.push(format!("let {name}: {rendered} = {input_text}"));
                seeded_env.insert(
                    local,
                    MirValue {
                        text: name,
                        ty: input.ty,
                        shape: MirShape::Plain,
                    },
                );
            }
            nested.eval_machine_seeded(seeded_env, declarations, None)?
        } else {
            nested.eval_machine_hoisted(inputs, hoist)?
        };
        if matches!(dest_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
            let target = nested
                .aliases
                .borrow()
                .get(&mir::RETURN_PLACE)
                .cloned()
                .ok_or("machine mutable return provenance")?;
            let shape = nested
                .alias_shapes
                .borrow()
                .get(&mir::RETURN_PLACE)
                .cloned()
                .ok_or("machine mutable return shape")?;
            let MirShape::MutSliceAddress { element, align, projection, setup, .. } = shape else {
                return Err("machine mutable return view".into());
            };
            if setup.is_some() {
                return Err("machine mutable return effect".into());
            }
            let provenance = format!("baMview{}x{}", self.depth, self.mutable_view_declarations.len());
            self.mutable_view_declarations.push(format!(
                "let {provenance}: (u64, u64) = (0u64, 0u64)"
            ));
            let setup_text = format!("{provenance} = {text}");
            return Ok(MirValue {
                text: target,
                ty: dest_ty,
                shape: MirShape::MutSliceAddress {
                    element,
                    projection,
                    align,
                    start: format!("({provenance}).0"),
                    end: format!("({provenance}).1"),
                    setup: Some(setup_text),
                },
            });
        }
        Ok(MirValue {
            text,
            ty: dest_ty,
            shape: MirShape::Plain,
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // MIR machine locals use the same partial representation as the caller's
    // access-restricted view. This applies both to a shared reference to a
    // partial struct and to a transparently projected shared Arc payload.
    pub(super) fn mir_partial_view_mirror(&self, ty: Ty<'tcx>) -> bool {
        let payload = if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
            Some(*inner)
        } else {
            self.program.types.shared_handle_target(ty).or(Some(ty))
        };
        payload.is_some_and(|payload| {
            payload.ty_adt_def().is_some_and(|def| {
                self.program.types.views.contains_key(&def.did())
                    && !self.program.types.names.contains_key(&def.did())
            })
        })
    }

    fn mir_machine_type(&self, ty: Ty<'tcx>) -> Code {
        if let Some(def) = ty.ty_adt_def()
            && self.program.types.views.contains_key(&def.did())
            && !self.program.types.names.contains_key(&def.did())
        {
            return self.program.types.partial_view_type(ty);
        }
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && let Some(def) = inner.ty_adt_def()
            && self.program.types.views.contains_key(&def.did())
            && !self.program.types.names.contains_key(&def.did())
        {
            return self.program.types.partial_view_type(*inner);
        }
        if let Some(target) = self.program.types.shared_handle_target(ty)
            && let Some(def) = target.ty_adt_def()
            && self.program.types.views.contains_key(&def.did())
            && !self.program.types.names.contains_key(&def.did())
        {
            return self.program.types.partial_view_type(target);
        }
        self.ty(ty)
    }

    // Recover an assignable place only if all the dependency does is
    // reborrow the receiver's fields, forward a loan or unsize an array.
    // Follow the provenance of the return local through moves and gotos.
    pub(super) fn mir_mut_slice_place(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        receiver: String,
    ) -> Code {
        if !self.tcx.is_mir_available(id)
            || track_caller(self.tcx, id)
            || self.tcx.fn_sig(id).skip_binder().safety().is_unsafe()
            || self.tcx.generics_of(id).count() != args.len()
        {
            return Err("unproven mutable slice method".into());
        }
        let body = self.tcx.optimized_mir(id);
        let mut machine = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: true,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        let input = mir::Local::from_usize(1);
        let mutable_ref = |ty: Ty<'tcx>| matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut));
        if body.arg_count != 1
            || !mutable_ref(machine.local_ty(input))
            || !crate::types::mutable_slice(machine.local_ty(mir::RETURN_PLACE))
        {
            return Err("mutable slice signature".into());
        }
        machine.aliases.borrow_mut().insert(input, receiver);
        let mut block = mir::START_BLOCK;
        let mut seen = HashSet::new();
        while seen.insert(block) {
            let data = &body.basic_blocks[block];
            for statement in &data.statements {
                let (dest, rhs) = match &statement.kind {
                    mir::StatementKind::Assign(pair) => &**pair,
                    mir::StatementKind::StorageLive(local)
                    | mir::StatementKind::StorageDead(local) => {
                        machine.aliases.borrow_mut().remove(local);
                        continue;
                    }
                    mir::StatementKind::Nop => continue,
                    _ => return Err("mutable slice side effect".into()),
                };
                if !dest.projection.is_empty() || !mutable_ref(machine.local_ty(dest.local)) {
                    return Err("mutable slice write".into());
                }
                let place = match rhs {
                    mir::Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
                        if let [mir::PlaceElem::Deref, fields @ ..] =
                            place.projection.as_slice()
                            && fields
                                .iter()
                                .all(|elem| matches!(elem, mir::PlaceElem::Field(..))) =>
                    {
                        machine.machine_place_target(*place, &HashMap::new())?
                    }
                    mir::Rvalue::Use(operand, _)
                    | mir::Rvalue::Cast(
                        mir::CastKind::PointerCoercion(ty::adjustment::PointerCoercion::Unsize, _),
                        operand,
                        _,
                    ) => {
                        let local = operand
                            .place()
                            .and_then(|p| p.as_local())
                            .ok_or("slice move")?;
                        if matches!(rhs, mir::Rvalue::Cast(..))
                            && !matches!((machine.local_ty(local).peel_refs().kind(),
                                machine.local_ty(dest.local).peel_refs().kind()),
                                (ty::Array(a, _), ty::Slice(b)) if a == b)
                        {
                            return Err("unsupported slice coercion".into());
                        }
                        machine
                            .aliases
                            .borrow()
                            .get(&local)
                            .cloned()
                            .ok_or("unknown loan")?
                    }
                    _ => return Err("mutable slice provenance".into()),
                };
                machine.aliases.borrow_mut().insert(dest.local, place);
            }
            match data.terminator().kind {
                mir::TerminatorKind::Return => {
                    return machine
                        .aliases
                        .borrow_mut()
                        .remove(&mir::RETURN_PLACE)
                        .ok_or("missing slice loan".into());
                }
                mir::TerminatorKind::Goto { target } => block = target,
                _ => return Err("mutable slice control flow".into()),
            }
        }
        Err("cyclic slice loan".into())
    }

    // Inline a non-local mutable method by making its receiver borrow an
    // alias of the exclusive HIR place. This is the MIR-level form of the
    // mutable-loan rule: no reference value is materialised, and every write
    // in the callee is a write to the same caller place.
    pub(super) fn external_mir_mut_call(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        site: &'tcx Expr<'tcx>,
        hir_args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        self.external_mir_mut_call_inner(id, args, site, hir_args, None, None)
    }

    // The receiver of a consumed iterator can be bound once by the caller and
    // then advanced repeatedly. In that case the remaining HIR arguments are
    // only the non-receiver inputs; ordinary calls pass the receiver as
    // hir_args[0] exactly as rustc does.
    pub(super) fn external_mir_mut_call_bound(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        site: &'tcx Expr<'tcx>,
        receiver_place: &str,
        receiver_ty: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        self.external_mir_mut_call_inner(
            id,
            args,
            site,
            &[],
            Some((receiver_place, receiver_ty)),
            None,
        )
    }

    pub(super) fn external_mir_mut_call_inner(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        site: &'tcx Expr<'tcx>,
        hir_args: &[&'tcx Expr<'tcx>],
        bound_receiver: Option<(&str, Ty<'tcx>)>,
        slice: Option<SliceReborrow<'_, 'tcx>>,
    ) -> Result<Option<String>, String> {
        // An unsafe trait-method contract is a caller precondition, not an
        // effect. Inputs satisfying it must be exact; violations are already
        // Rust UB and may become traps in the checked representation below.
        // Unsafe operations in the body itself still fail the MIR scan unless
        // proven. Inherent unsafe methods remain outside this increment.
        let unsafe_trait_method = self.tcx.fn_sig(id).skip_binder().safety().is_unsafe() && {
            let owner = self.tcx.trait_of_assoc(id).or_else(|| {
                let imp = self.tcx.impl_of_assoc(id)?;
                matches!(self.tcx.def_kind(imp), hir::def::DefKind::Impl { of_trait: true })
                    .then(|| self.tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().def_id)
            });
            owner.is_some()
        };
        if id.is_local()
            || !self.tcx.is_mir_available(id)
            || self.tcx.intrinsic(id).is_some()
            || (self.tcx.fn_sig(id).skip_binder().safety().is_unsafe() && !unsafe_trait_method)
            || args.len() != self.tcx.generics_of(id).count()
        {
            return Ok(None);
        }
        let body = self.tcx.optimized_mir(id);
        let bound = bound_receiver.is_some();
        if body.arg_count == 0 || hir_args.len() + usize::from(bound) != body.arg_count {
            return Ok(None);
        }
        let input_types: Vec<_> = {
            let probe = MirInline {
                lower: self,
                body,
                args,
                depth: 0,
                frame: MirInline::next_frame(),
                aliases: std::cell::RefCell::new(HashMap::new()),
                alias_shapes: std::cell::RefCell::new(HashMap::new()),
                closures: std::cell::RefCell::new(HashMap::new()),
                closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
                machine: false,
                has_bounds_check: false,
                enum_constraints: Vec::new(),
                fmt_tail: false,
                mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
            };
            (1..=body.arg_count)
                .map(|index| {
                    probe.instantiate_ty(body.local_decls[mir::Local::from_usize(index)].ty)
                })
                .collect()
        };
        let ty::Ref(_, _, hir::Mutability::Mut) = input_types[0].kind() else {
            return Ok(None);
        };
        if input_types[1..].iter().any(|input| match input.kind() {
            ty::Closure(..) => true,
            ty::Ref(_, _, hir::Mutability::Mut) => true,
            ty::Ref(_, _, hir::Mutability::Not) => !self.program.types.snapshot_ref(*input),
            _ if input.has_escaping_bound_vars() => true,
            _ => !self.program.types.is_copy(*input),
        }) {
            return Ok(None);
        }
        let output_ty = {
            let probe = MirInline {
                lower: self,
                body,
                args,
                depth: 0,
                frame: MirInline::next_frame(),
                aliases: std::cell::RefCell::new(HashMap::new()),
                alias_shapes: std::cell::RefCell::new(HashMap::new()),
                closures: std::cell::RefCell::new(HashMap::new()),
                closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
                machine: false,
                has_bounds_check: false,
                enum_constraints: Vec::new(),
                fmt_tail: false,
                mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
            };
            probe.instantiate_ty(body.return_ty())
        };
        // Only iterator adapters have a cursor representation that keeps
        // snapshots separate from the original storage of a yielded borrow.
        let snapshot_refs = self.check.type_dependent_def_id(site.hir_id)
            .and_then(|method| self.tcx.trait_of_assoc(method))
            .is_some_and(|tr| self.tcx.lang_items().iterator_trait() == Some(tr))
            && self.program.types.snapshot_borrowed_output(output_ty);
        if let Some(reborrow) = &slice {
            if !matches!(output_ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                if *inner == reborrow.wrapper) {
                return Ok(None);
            }
        } else if output_ty.walk().any(|part| {
            part.as_type().is_some_and(|ty| match ty.kind() {
                ty::Ref(_, _, hir::Mutability::Mut) | ty::Dynamic(..) | ty::Alias(..) => true,
                ty::Ref(_, _, hir::Mutability::Not) => !snapshot_refs,
                _ => false,
            })
        }) {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let (receiver_ty, receiver_place) = if let Some((place, receiver_ty)) = bound_receiver {
            (receiver_ty, place.to_owned())
        } else {
            let raw_receiver_ty = self.check.expr_ty(hir_args[0]);
            let receiver_ty = crate::types::reveal_local_iterators_deep(self.tcx, raw_receiver_ty, 0);
            let temporary_receiver = receiver_ty != raw_receiver_ty
                && !receiver_ty.is_ref()
                && !hir_args[0].is_syntactic_place_expr()
                && !receiver_ty.needs_drop(
                    self.tcx,
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                );
            let place = if temporary_receiver {
                // An owned non-place temporary cannot be observed after the call.
                // It can therefore be materialized as a mutable machine slot; the
                // needs_drop check above excludes an end-of-scope Drop effect.
                let temporary = self.unique_local(format!(
                    "baMaTemp{}",
                    site.hir_id.local_id.as_u32()
                ));
                let rendered = self.ty(receiver_ty)?;
                let value = self.expr(hir_args[0])?;
                lines.push(format!("let {temporary}: {rendered} = {value}"));
                temporary
            } else {
                let Some(place) = self.exclusive_place(hir_args[0], &mut lines)? else {
                    return Ok(None);
                };
                place
            };
            (receiver_ty, place)
        };
        let ty::Ref(_, expected_receiver, hir::Mutability::Mut) = input_types[0].kind() else {
            return Ok(None);
        };
        let receiver_matches = receiver_ty == *expected_receiver
            || matches!(receiver_ty.kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == *expected_receiver);
        if !receiver_matches {
            return Ok(None);
        }
        let mut machine = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: true,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        machine
            .aliases
            .borrow_mut()
            .insert(mir::Local::from_usize(1), receiver_place.clone());
        let mut env: HashMap<mir::Local, MirValue<'tcx>> = HashMap::new();
        let mut declarations = Vec::new();
        let extra_args = if bound { hir_args } else { &hir_args[1..] };
        for (extra_index, arg) in extra_args.iter().enumerate() {
            let index = extra_index + 1;
            let input_ty = input_types[index];
            let local = mir::Local::from_usize(index + 1);
            let name = format!("baMa0x{}", local.as_usize());
            let rendered = machine.machine_local_type(input_ty)?;
            let value = machine.lower.expr(arg)?;
            declarations.push(format!("let {name}: {rendered} = {value}"));
            env.insert(
                local,
                MirValue {
                    text: name,
                    ty: input_ty,
                    shape: MirShape::Plain,
                },
            );
        }
        let result = machine.eval_machine_seeded(env, declarations, None)?;
        if let Some(reborrow) = slice {
            let SliceReborrow { wrapper, element, project, args, bounds, statements, at_access } = reborrow;
            let base = machine.aliases.borrow_mut().remove(&mir::RETURN_PLACE)
                .ok_or("missing slice base")?;
            let Some(MirShape::MutSliceAddress {
                element: stored, projection, setup: None, ..
            }) = machine.alias_shapes.borrow_mut().remove(&mir::RETURN_PLACE) else {
                return Err("unproven mutable slice owner".into());
            };
            let ty::Adt(def, params) = *expected_receiver.kind() else {
                return Err("mutable slice receiver".into());
            };
            // Only an owned Vec field of the receiver can carry the range
            // out of the machine. A machine temporary would die here.
            if stored != element || !def.is_struct() || def.has_dtor(machine.tcx())
                || !def.non_enum_variant().fields.iter().any(|field| {
                    let field_ty = machine.tcx().type_of(field.did)
                        .instantiate(machine.tcx(), params).skip_normalization();
                    machine.lower.program.types.vec_element(field_ty) == Some(element)
                        && base == format!("{receiver_place}.{}", ident(field.name))
                })
            {
                return Err("mutable slice storage".into());
            }
            lines.push(result);
            let range = block(&lines);
            if let Some(constructor) = projection.as_ref() {
                let tcx = machine.tcx();
                let owner = tcx.trait_of_assoc(project).ok_or("slice projection trait")?;
                let sig = tcx.fn_sig(project).instantiate_identity().skip_normalization().skip_binder();
                if !machine.mir_trait_bound_proven(owner, wrapper)
                    || args.types().collect::<Vec<_>>() != [wrapper]
                    || args.iter().any(|arg| arg.as_const().is_some())
                    || sig.safety().is_unsafe()
                    || !matches!((sig.inputs(), sig.output().kind()),
                        ([input], ty::Ref(out, t, hir::Mutability::Mut))
                        if t.is_slice() && !out.is_static() && matches!(input.kind(),
                            ty::Ref(region, t, hir::Mutability::Mut) if region == out && t.is_param(0)))
                {
                    return Err("unproven projected reborrow".into());
                }
                // The constructor's prepare operation ran at its MIR call.
                // Require a separate witness for the reborrow, which can
                // itself mutate the storage or return a narrower subrange.
                let witness = format!("{constructor}_{}_{}", trait_name(tcx, owner), ident(tcx.item_name(project)));
                let parameter = machine.lower.ty(wrapper)?;
                let view_args = tcx.mk_args(&[wrapper.into(), element.into()]);
                self.method_witnesses.push((rustc_span::Symbol::intern(&witness), view_args));
                self.program.types.witness_declarations.borrow_mut().insert(
                    witness.clone(),
                    format!("pub trait {witness}<T> {{
    fn reborrow(mut data: [T], range: (u64, u64), tag: Option<Self>) -> (u64, u64)
}}"),
                );
                let initial = self.unique_local(format!("{bounds}Initial"));
                statements.push(format!("let {initial}: (u64, u64) = {range}"));
                at_access.unwrap_or(statements).push(format!(
                    "let {bounds}: (u64, u64) = {witness}.reborrow(mut {base}, {initial}, Option<{parameter}>.None)"
                ));
            } else {
                let layout = super::transparent::transparent_array(self.tcx, wrapper)
                    .filter(|layout| layout.element == element && self.program.types.is_copy(wrapper))
                    .ok_or("unproven mutable array layout")?;
                // With one field, any pure field-only projection from this
                // receiver to an unsized array must borrow that field.
                self.mir_mut_slice_place(project, args, receiver_place)?;
                statements.push(format!("let {bounds}: (u64, u64) = {range}"));
                statements.push(format!("assert {bounds}.1 - {bounds}.0 == {}u64", layout.width));
            }
            return Ok(Some(base));
        }
        lines.push(result);
        if crate::types::result_parts(self.tcx, self.check.expr_ty(site)).is_some() {
            self.std_results.insert(site.hir_id);
        }
        Ok(Some(block(&lines)))
    }

    // Evaluate the only dynamic input once. Bind each subsequent result
    // before passing it to the next dependency operation.
    pub(super) fn getter_transform(
        &mut self,
        transform: &crate::program::GetterTransform<'tcx>,
        callback: String,
    ) -> Code {
        let body = self.tcx.optimized_mir(transform.owner);
        let mut machine = MirInline {
            lower: self,
            body,
            args: ty::GenericArgs::empty(),
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: RefCell::default(),
            alias_shapes: RefCell::default(),
            closures: RefCell::default(),
            closure_refs: RefCell::default(),
            affine_aliases: Default::default(),
            machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: true,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        let snapshot = machine.lower.unique_local("baSnapshot".into());
        let ty = machine.lower.ty(transform.borrowed.peel_refs())?;
        let mut lines = vec![format!("let {snapshot}: {ty} = {callback}()")];
        let mut current = machine.value(snapshot, transform.borrowed);
        for (index, &(id, args, output)) in transform.steps.iter().enumerate() {
            let tcx = machine.tcx();
            let text = if Some(id) == tcx.lang_items().clone_fn() {
                format!("({}).clone()", current.text)
            } else {
                machine.machine_call(id, args, vec![current], output, &[])?.text
            };
            let next = machine.lower.unique_local(format!("baTransformed{index}"));
            let ty = machine.lower.ty(output)?;
            lines.push(format!("let {next}: {ty} = {text}"));
            current = machine.value(next, output);
        }
        lines.push(current.text);
        Ok(block(&lines))
    }

    // A closure may implement Copy even when it mutates its own fields.
    // Do not share capture storage between independently copied values.
    fn borrowed_closure_arg(body: &mir::Body<'tcx>, arg: mir::Local) -> bool {
        use mir::visit::{PlaceContext, Visitor};
        struct Uses {
            arg: mir::Local,
            borrowed_only: bool,
        }
        impl<'tcx> Visitor<'tcx> for Uses {
            fn visit_local(&mut self, local: mir::Local, context: PlaceContext, _: mir::Location) {
                if local == self.arg && !matches!(context, PlaceContext::NonUse(_)) {
                    self.borrowed_only &= context.is_borrow() || context.is_drop();
                }
            }
        }
        let mut uses = Uses {
            arg,
            borrowed_only: true,
        };
        uses.visit_body(body);
        uses.borrowed_only
    }

    // Capture whole scalar locals at the argument's evaluation point. rustc
    // orders closure_captures like the fields of the MIR environment. Even a
    // Copy closure can have FnMut state, which needs separate storage.
    fn mir_closure_input(&self, arg: &'tcx Expr<'tcx>) -> Option<(MirShape<'tcx>, Vec<String>)> {
        let E::Closure(closure) = arg.kind else {
            return None;
        };
        let input = self.check.expr_ty(arg);
        if input != self.check.expr_ty_adjusted(arg) || !self.check.expr_adjustments(arg).is_empty()
        {
            return None;
        }
        let ty::Closure(id, args) = *input.kind() else {
            return None;
        };
        let upvars = args.as_closure().upvar_tys();
        let places = self.tcx.closure_captures(closure.def_id);
        if places.len() != upvars.len() {
            return None;
        }
        let mut setup = Vec::new();
        let mut captures = Vec::new();
        for (index, (capture, ty)) in places.iter().zip(upvars.iter()).enumerate() {
            if !matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
                || !capture.place.projections.is_empty()
                || self.check.instantiate(capture.place.base_ty) != ty
                || !(ty.is_numeric() || ty.is_bool() || ty.is_char())
                || wide_int(ty)
            {
                return None;
            }
            let key = capture.get_root_variable();
            let source = self
                .bindings
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.local_name(key));
            let text =
                self.unique_local(format!("baMirCap{}_{index}", arg.hir_id.local_id.as_u32()));
            setup.push(format!("let {text}: {} = {source}", self.ty(ty).ok()?));
            captures.push(MirValue {
                text,
                ty,
                shape: MirShape::ScalarCapture,
            });
        }
        Some((MirShape::Closure(id, args, captures), setup))
    }

    // Resolve an external nullary constructor at the concrete call edge.
    // Restrict evaluation to scalar data flow without calls or unwind edges.
    pub(crate) fn mir_scalar_constructor(
        &mut self,
        method: DefId,
        scalar: Ty<'tcx>,
    ) -> Option<String> {
        let tcx = self.tcx;
        let env = ty::TypingEnv::fully_monomorphized();
        let args = tcx.mk_args(&[scalar.into()]);
        if tcx.generics_of(method).count() != 1 || track_caller(tcx, method) {
            return None;
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if sig.safety().is_unsafe() || !sig.inputs().is_empty() || !sig.output().is_param(0) {
            return None;
        }
        let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
        let id = instance.def_id();
        if id.is_local() || !tcx.is_mir_available(id) || track_caller(tcx, id) {
            return None;
        }
        let body = tcx.optimized_mir(id);
        if body.arg_count != 0 || body.basic_blocks.iter().any(|bb| !matches!(
            bb.terminator().kind,
            mir::TerminatorKind::Goto { .. } | mir::TerminatorKind::SwitchInt { .. }
                | mir::TerminatorKind::Return
        )) {
            return None;
        }
        let mut machine = MirInline::structured(self, body, instance.args);
        let value = machine.eval_block(
            mir::BasicBlock::ZERO, HashMap::new(), &mut 220, &mut HashSet::new(),
        ).ok()?;
        (value.ty == scalar && matches!(value.shape, MirShape::ScalarConst(_))).then_some(value.text)
    }

    // Inline a small acyclic dependency body from MIR. This is deliberately a
    // value-level compiler for pure control flow: effects are only accepted
    // through explicitly understood standard operations. Anything else stays
    // a normal cross-crate call TODO.
    pub(super) fn external_mir_call(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        e: &'tcx Expr<'tcx>,
        hir_args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if id.is_local() {
            return Ok(None);
        }
        self.inline_mir_call(id, args, e, hir_args)
    }

    // The enum path must name the unit constructor itself. Constants and
    // expressions with the same type do not establish a discriminant.
    fn unit_constructor(&self, arg: &Expr<'tcx>) -> Option<rustc_abi::VariantIdx> {
        let E::Path(ref path) = arg.kind else { return None };
        let Res::Def(_, ctor) = self.check.qpath_res(path, arg.hir_id) else { return None };
        let input = self.check.expr_ty(arg);
        let def = input.ty_adt_def()?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if !def.is_enum() || !self.check.expr_adjustments(arg).is_empty()
            || !self.tcx.type_is_copy_modulo_regions(env, input)
        {
            return None;
        }
        def.variants().iter_enumerated().find_map(|(index, variant)| {
            (variant.fields.is_empty() && variant.ctor.is_some_and(|(_, id)| id == ctor))
                .then_some(index)
        })
    }

    // Evaluate a nonlocal Display implementation as the text it appends.
    // The receiver is already lowered by the caller; dynamic enum branches are
    // kept as runtime matches by the fmt evaluator rather than folded eagerly.
    pub(super) fn mir_display_text(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        text: String,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if id.is_local() || !Self::fmt_repeatable_through_refs(receiver) || !self.tcx.is_mir_available(id) {
            return Ok(None);
        }
        let receiver_ty = self.check.expr_ty_adjusted(receiver);
        let enum_allowed = self
            .expr_local_through_refs(receiver)
            .and_then(|key| self.fmt_enum_constraints.get(&key).cloned());
        let body = self.tcx.optimized_mir(id);
        if body.arg_count != 2 {
            return Ok(None);
        }
        let receiver = MirValue {
            text: text.clone(),
            ty: receiver_ty,
            shape: MirShape::Plain,
        };
        let mut shell = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: std::cell::RefCell::new(HashMap::new()),
            alias_shapes: std::cell::RefCell::new(HashMap::new()),
            closures: std::cell::RefCell::new(HashMap::new()),
            closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            machine: false,
            has_bounds_check: false,
            enum_constraints: enum_allowed
                .map(|allowed| vec![(text.clone(), receiver_ty.peel_refs(), allowed)])
                .unwrap_or_default(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        match shell.eval_write_fmt(id, args, &receiver) {
            Ok(text) => Ok(Some(text)),
            Err(_) => Ok(None),
        }
    }

    pub(super) fn format_object_argument(&mut self, arg: &'tcx Expr<'tcx>) -> Code {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, local) = arg.kind else {
            return Err("format object source".into());
        };
        let ty::Ref(_, object, hir::Mutability::Not) = *self.check.expr_ty_adjusted(arg).kind() else {
            return Err("format object borrow".into());
        };
        let ty = self.check.expr_ty(local);
        if self.expr_local(local).is_none()
            || !self.check.expr_adjustments(local).is_empty()
            || !crate::program::object_reborrow(self.check.expr_adjustments(arg))
            || !matches!(ty.kind(), ty::Param(_))
            || !self.tcx.is_mir_available(self.id)
        {
            return Err("unproven format object capture".into());
        }
        let body = self.tcx.optimized_mir(self.id);
        let args = ty::GenericArgs::identity_for_item(self.tcx, self.id);
        let receiver = MirValue { text: self.expr(local)?, ty, shape: MirShape::Plain };
        let mut inline = MirInline::structured(self, body, args);
        let text = inline.mir_dyn_display_text(&receiver, object, ty)?;
        Ok(format!("{{ () -> str => {text} }}"))
    }

    pub(crate) fn format_object_body(
        &mut self,
        source: &'tcx hir::Body<'tcx>,
        mode: crate::program::FormatObject,
    ) -> Code {
        let sig = normalized_signature(self.tcx, self.key)?;
        let body = self.tcx.optimized_mir(self.id);
        if let crate::program::FormatObject::Forward(binding) = mode {
            let args = ty::GenericArgs::identity_for_item(self.tcx, self.id);
            MirInline::structured(self, body, args).display_protocol(sig.inputs()[1].peel_refs())?;
            let code = self.expr(source.value)?;
            if self.forwarded_format_args.is_empty()
                || !crate::program::only_borrow_uses(source, binding, &self.forwarded_format_args)
            {
                return Err("unproven format object use".into());
            }
            return Ok(code);
        }
        let function = &self.program.functions[&self.key];
        let mut env = HashMap::new();
        for (i, ty) in sig.inputs().iter().enumerate() {
            env.insert(mir::Local::from_usize(i + 1), MirValue {
                text: function.params[i].0.clone(),
                ty: *ty,
                shape: if i == 1 { MirShape::FormatCallback } else { MirShape::Plain },
            });
        }
        let mut inline = MirInline::structured(self, body, ty::GenericArgs::empty());
        let value = inline.eval_block(mir::BasicBlock::ZERO, env, &mut 220, &mut HashSet::new())?;
        let MirShape::LocalTail(target) = value.shape else {
            return Err("format object consumer".into());
        };
        self.calls.push(crate::program::Call { target, handles_error: false, origins: vec![None] });
        Ok(block(&[value.text]))
    }

    pub(super) fn inline_mir_call(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        e: &'tcx Expr<'tcx>,
        hir_args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !self.tcx.is_mir_available(id)
            || self.tcx.intrinsic(id).is_some()
        {
                        return Ok(None);
        }
        if args.len() != self.tcx.generics_of(id).count() {
                        return Ok(None);
        }
        let recovered_inputs: Vec<(Ty<'tcx>, Option<(Ty<'tcx>, Ty<'tcx>)>)> = hir_args
            .iter()
            .map(|arg| {
                let adjusted = self.check.expr_ty_adjusted(arg);
                let unadjusted = self.check.expr_ty(arg);
                // A concrete value coerced to a trait object still carries its
                // concrete implementation. Accept only the simple coercion
                // chain whose final step is an unsize: builtin dereferences
                // and shared borrows do not run user code. The concrete type
                // is kept for the erased value, while the object type is
                // retained in the MIR shape so formatting cannot confuse it
                // with a direct Display implementation of the implementor.
                if let ty::Ref(_, object, hir::Mutability::Not) = adjusted.kind()
                    && matches!(object.kind(), ty::Dynamic(..))
                {
                    let chain = self.check.expr_adjustments(arg);
                    let implementor = chain
                        .iter()
                        .rposition(|adjustment| {
                            matches!(
                                adjustment.kind,
                                Adjust::Pointer(
                                    rustc_middle::ty::adjustment::PointerCoercion::Unsize
                                )
                            )
                        })
                        .filter(|&position| {
                            position + 1 == chain.len()
                                && chain[..position].iter().all(|adjustment| {
                                    matches!(
                                        adjustment.kind,
                                        Adjust::Deref(DerefAdjustKind::Builtin)
                                            | Adjust::Borrow(_)
                                    )
                                })
                        })
                        .and_then(|position| {
                            let before = if position == 0 {
                                unadjusted
                            } else {
                                self.check.instantiate(chain[position - 1].target)
                            };
                            match before.kind() {
                                ty::Ref(_, implementor, hir::Mutability::Not) => Some(*implementor),
                                _ => None,
                            }
                        });
                    if let Some(implementor) = implementor {
                        return (implementor, Some((*object, implementor)));
                    }
                    return (adjusted, None);
                }
                (adjusted, None)
            })
            .collect();
        // A local formatter adapter with an unrepresentable dyn parameter
        // can be specialized at a direct call with inert, closed inputs.
        // Only return an actual translated consumer of the resulting text.
        let local_variant = if id.is_local()
            && let [variant, description] = hir_args
            && recovered_inputs[1].1.is_some()
            && matches!(description.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, text)
                 if matches!(text.kind, E::Lit(lit) if matches!(lit.node, LitKind::Str(..))))
        {
            self.unit_constructor(variant)
        } else {
            None
        };
        let input_types: Vec<_> = recovered_inputs.iter().map(|(input, _)| *input).collect();
        let unsafe_read = self.tcx.fn_sig(id).skip_binder().safety().is_unsafe();
        if unsafe_read && !super::range_reader::shared_range_reader(
            &self.program.types, self.tcx.optimized_mir(id), &input_types, self.check.expr_ty(e),
        ) {
                        return Ok(None);
        }
        let mutable_input_count = input_types
            .iter()
            .filter(|input| matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
            .count();
        // A reference escaping a mutable argument requires a proven
        // relationship to the caller's storage, even inside an Option.
        let output = self.check.expr_ty(e);
        if mutable_input_count != 0 && self.program.types.borrowed(output) {
            // Iterator::Item cannot depend on the lifetime of the temporary
            // &mut self loan. Only copy immutable snapshot data across it.
            let iterator_item = self.tcx
                .opt_associated_item(id)
                .and_then(|item| item.trait_item_def_id())
                .is_some_and(|method| self.tcx.is_lang_item(method, LangItem::IteratorNext));
            if !iterator_item || !self.program.types.snapshot_borrowed_output(output) {
                                return Ok(None);
            }
        }
        // Keep shared local references connected to their original binding.
        // A constant path, unlike a local, may construct a fresh temporary.
        let shared_local = |lower: &Self, input: Ty<'tcx>, arg: &Expr<'tcx>| {
            matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Not))
                && (lower.temporary_loan_roots.contains_key(&arg.hir_id)
                    || matches!(arg.kind, hir::ExprKind::Path(hir::QPath::Resolved(_, path))
                        if matches!(path.res, Res::Local(_))))
        };
        let body = self.tcx.optimized_mir(id);
        if mutable_input_count > 1
            || input_types
                .iter()
                .zip(&recovered_inputs)
                .zip(hir_args)
                .enumerate()
                .any(|(position, ((input, (_, recovered)), arg))| match input.kind() {
                    // The erased value was reached through a shared borrow before
                    // the unsize coercion. It is an input to the implementation
                    // selected for the object, not a move of the implementor.
                    _ if recovered.is_some() => false,
                    _ if shared_local(self, *input, arg) => false,
                    ty::Ref(_, _, hir::Mutability::Mut) => false,
                    ty::Ref(_, _, hir::Mutability::Not) => !self.program.types.snapshot_ref(*input),
                    _ if input.has_escaping_bound_vars() => true,
                    // By-value inputs move into the inline exactly once
                    // (affine Blood semantics match) whenever the MIR drop
                    // proof holds for their local: an input consumed without
                    // any drop terminator needs no drop glue on any path, so
                    // the affine move is the exact semantics. Inputs whose
                    // consumption involves drop glue or early-return drops
                    // fall back to the representability requirement.
                    _ if mir_input_drop_free(
                        body,
                        mir::Local::from_usize(position + 1),
                        self.tcx,
                        |dropped| {
                            !self.program.types.has_observable_drop(
                                dropped,
                                ty::TypingEnv::post_analysis(self.tcx, self.id),
                            )
                        },
                        |dropped| {
                            ty::EarlyBinder::bind(self.tcx, dropped)
                                .instantiate(self.tcx, args)
                                .skip_normalization()
                        },
                    ) => false,
                    _ => {
                        !self.program.types.is_copy(*input)
                            && !self.program.types.cloneable_data(*input)
                            && !self.mir_partial_view_mirror(*input)
                    }
                })
        {
            return Ok(None);
        }
        if body.arg_count != hir_args.len() {
                        return Ok(None);
        }
        let mut closure_inputs = Vec::new();
        for (index, arg) in hir_args.iter().enumerate() {
            let input = self.mir_closure_input(arg);
            if input.is_none()
                && let ty::Closure(_, args) = input_types[index].kind()
                && !args.as_closure().upvar_tys().is_empty()
            {
                                return Ok(None);
            }
            if let Some((_, setup)) = &input
                && !setup.is_empty()
                && !Self::borrowed_closure_arg(body, mir::Local::from_usize(index + 1))
            {
                                return Ok(None);
            }
            closure_inputs.push(input);
        }
        let mut mutable_targets: Vec<Option<(String, Vec<String>)>> =
            (0..hir_args.len()).map(|_| None).collect();
        for (index, input) in input_types.iter().enumerate() {
            if !matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                continue;
            }
            let mut setup = Vec::new();
            let Some(place) = self.exclusive_place(hir_args[index], &mut setup)? else {
                                return Ok(None);
            };
            mutable_targets[index] = Some((place, setup));
        }
        let erased_input = recovered_inputs.iter().any(|(_, recovered)| recovered.is_some());
        let snapshot_shared = |input: Ty<'tcx>| {
            erased_input && matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Not))
        };
        let suffix = e.hir_id.local_id.as_u32();
        let mut names = Vec::new();
        let mut env = HashMap::new();
        for (index, arg) in hir_args.iter().enumerate() {
            let input_ty = input_types[index];
            let name = if shared_local(self, input_ty, arg) && !snapshot_shared(input_ty) {
                self.expr(arg)?
            } else {
                self.unique_local(format!("baMirArg{suffix}_{index}"))
            };
            names.push(name.clone());
            let (text, shape) = if let Some((place, _)) = &mutable_targets[index] {
                (place.clone(), MirShape::MutablePlace)
            } else if index == 0 && let Some(variant) = local_variant {
                (name.clone(), MirShape::Adt { variant, fields: Vec::new() })
            } else {
                (
                    name.clone(),
                    if self.program.types.is_partial_view(input_ty)
                        && input_ty.needs_drop(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
                    {
                        if !self.empty_partial_input(arg, input_ty) {
                            // Preserve a more specific failure in the producer,
                            // such as an unproven Clone before the update.
                            self.expr(arg)?;
                            return Err("mir partial input with unknown drop state".into());
                        }
                        MirShape::EmptyPartial
                    } else if let Some((shape, _)) = &closure_inputs[index] {
                        shape.clone()
                    } else if let ty::Param(param) = input_ty.peel_refs().kind()
                        && let Some(callable) = self
                            .program
                            .functions
                            .get(&self.key)
                            .and_then(|function| function.callables.get(&param.index))
                    {
                        // A callable parameter enters the machine as the
                        // callable value itself. Keeping it virtual lets
                        // adapter fields carry it without materialisation.
                        MirShape::CallableParam(callable.moves.clone())
                    } else {
                        recovered_inputs[index]
                            .1
                            .map(|(object, implementor)| MirShape::DynConcrete {
                                object,
                                implementor,
                            })
                            .unwrap_or(MirShape::Plain)
                    },
                )
            };
            env.insert(
                mir::Local::from_usize(index + 1),
                MirValue {
                    text,
                    ty: input_ty,
                    shape,
                },
            );
        }
        let mut inline = MirInline::structured(self, body, args);
        let mut gas = 220;
        let mut path = HashSet::new();
        let structured_result = if mutable_targets.iter().any(Option::is_some)
            || closure_inputs.iter().flatten().any(|(_, setup)| !setup.is_empty())
        {
            Err("machine input".into())
        } else {
            inline.eval_block(mir::BasicBlock::ZERO, env.clone(), &mut gas, &mut path)
        };
        let result = match structured_result {
                Ok(result) if id.is_local() && !matches!(result.shape, MirShape::LocalTail(_)) => {
                                        return Ok(None);
                }
                Err(_) if id.is_local() => return Ok(None),
                Ok(result) => result,
                Err(_) if unsafe_read => return Ok(None),
                Err(structured_error) => {
                    // Cyclic bodies cannot be structured expressions, but the
                    // state machine evaluates them as machine iterations.
                    let inputs: Vec<MirValue> = (0..hir_args.len())
                        .filter_map(|index| env.get(&mir::Local::from_usize(index + 1)).cloned())
                        .collect();
                    let mut machine = MirInline {
                        lower: self,
                        body,
                        args,
                        depth: 0,
                        frame: MirInline::next_frame(),
                        aliases: std::cell::RefCell::new(HashMap::new()),
                        alias_shapes: std::cell::RefCell::new(HashMap::new()),
                        closures: std::cell::RefCell::new(HashMap::new()),
                        closure_refs: std::cell::RefCell::new(HashMap::new()),
                        affine_aliases: Default::default(),
                        machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
                        machine: true,
                        has_bounds_check: false,
                        enum_constraints: Vec::new(),
                        fmt_tail: false,
                        mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
                    };
                    match machine.eval_machine(inputs) {
                        Ok(text) => {
                            let ty = machine.instantiate_ty(body.return_ty());
                            MirValue {
                                text,
                                ty,
                                shape: MirShape::Plain,
                            }
                        }
                        Err(cause) => {
                            return Ok(None);
                        }
                    }
                }
            };
        let mut result = result;
        result.shape = MirInline::strip_slice_len_provenance(&result.shape);
        if MirInline::shape_has_address(&result.shape)
            || MirInline::shape_has_erased_dyn(&result.shape)
        {
                        return Ok(None);
        }
        let output = self.check.expr_ty(e);
        let result = if let ty::Ref(_, inner, hir::Mutability::Not) = output.kind() {
            if !self.program.types.snapshot_ref(output) {
                                return Ok(None);
            }
            MirValue {
                text: format!("({}).clone()", result.text),
                ty: *inner,
                shape: result.shape,
            }
        } else {
            result
        };
        let mut lines = Vec::new();
        for (index, arg) in hir_args.iter().enumerate() {
            let input_ty = input_types[index];
            if shared_local(self, input_ty, arg) && !snapshot_shared(input_ty) {
                continue;
            }
            let name = &names[index];
            if let Some((_, setup)) = &mutable_targets[index] {
                lines.extend(setup.iter().cloned());
                continue;
            }
            let value = match &closure_inputs[index] {
                Some((_, setup)) if !setup.is_empty() => {
                    lines.extend(setup.iter().cloned());
                    continue;
                }
                Some(_) => "()".into(),
                None => self.expr(arg)?,
            };
            let value = if snapshot_shared(input_ty) {
                format!("({value}).clone()")
            } else {
                value
            };
            // A borrowed input cannot bind a composite expression directly:
            // the owner inside the block would die at the block end. Rust
            // keeps the temporary in the caller frame, so bind it first and
            // take the view from the owned local.
            if matches!(input_ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                && value.trim_start().starts_with('{')
            {
                let owned = self.unique_local(format!("baMirOwn{suffix}_{index}"));
                lines.push(format!("let {owned} = {value}"));
                lines.push(format!(
                    "let {name}: {} = {owned}",
                    self.mir_machine_type(input_ty)?
                ));
            } else {
                lines.push(format!(
                    "let {name}: {} = {value}",
                    self.mir_machine_type(input_ty)?
                ));
            }
        }
        if let MirShape::LocalTail(target) = result.shape {
            let function = &self.program.functions[&target];
            self.calls.push(crate::program::Call {
                target,
                handles_error: function.error.is_some(),
                origins: vec![None; function.params.len()],
            });
        }
        lines.push(result.text);
        if crate::types::result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
            self.std_results.insert(e.hir_id);
        }
        Ok(Some(block(&lines)))
    }
}
