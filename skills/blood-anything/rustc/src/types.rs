use hir::def_id::DefId;
use rustc_middle::ty::{self, Interner, Ty, TyCtxt, TypeVisitableExt, Upcast, consts::ConstExt};
use rustc_span::sym;
use std::cell::RefCell;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) fn rand_0_10_5_biased_configured() -> bool {
    std::env::var_os("BA_RAND_0_10_5_BIASED").is_some()
}


#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum NumBigIntKind {
    Uint,
    Int,
}

fn verified_num_bigint_file(tcx: TyCtxt<'_>, id: rustc_span::def_id::DefId) -> bool {
    let file = tcx
        .sess
        .source_map()
        .lookup_source_file(tcx.def_span(id).lo());
    matches!(
        file.src_hash.to_string().as_str(),
        "md5=0f470c2d987f743100a79af8cb048a29"
            | "sha256=b2a37538d35c0e7683ce3d311109a7dd59cf498635855598c42b2267c0ce5384"
            | "md5=c648e406b0381d98b6a2e762ea5ad858"
            | "sha256=bbed782925af8f9a3c15a02f94154548df92f37aee6b8593597d192533f25c13"
    )
}

pub(crate) fn num_bigint_kind(tcx: TyCtxt<'_>, ty: Ty<'_>) -> Option<NumBigIntKind> {
    std::env::var_os("BA_VERIFIED_NUM_BIGINT")?;
    let ty::Adt(def, _) = ty.peel_refs().kind() else {
        return None;
    };
    let id = def.did();
    if tcx.crate_name(id.krate).as_str() != "num_bigint" || !verified_num_bigint_file(tcx, id) {
        return None;
    }
    match tcx.item_name(id).as_str() {
        "BigUint" => Some(NumBigIntKind::Uint),
        "BigInt" => Some(NumBigIntKind::Int),
        _ => None,
    }
}

pub(crate) mod ndarray;
pub(crate) mod views;
pub(crate) mod owned_chain;
mod vector_tree;
pub(crate) use vector_tree::{BinaryTree, MapTree, VectorTree};

pub type Code = Result<String, String>;

pub fn wide_int(ty: Ty<'_>) -> bool {
    matches!(
        ty.kind(),
        ty::Int(ty::IntTy::I128) | ty::Uint(ty::UintTy::U128)
    )
}


// A type no value of can ever exist: the never type, an empty enum, an enum
// whose every variant carries an uninhabited field, or a struct/tuple with at
// least one uninhabited field. Safe Rust can neither construct nor match such
// a value, so mapping it to unit in Blood is exact: every position it appears
// in is unreachable, and any body that would produce it always diverges or
// fails before that point. The depth bound keeps recursive types finite; a
// cut-off search is conservative and only ever loses the optimization.
pub fn uninhabited_ty<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, depth: usize) -> bool {
    if depth > 16 {
        return false;
    }
    match ty.kind() {
        ty::Never => true,
        ty::Tuple(elems) => elems.iter().any(|e| uninhabited_ty(tcx, e, depth + 1)),
        ty::Adt(def, args) => {
            let field_uninhabited = |variant: &ty::VariantDef| {
                variant.fields.iter().any(|f| {
                    let ft = tcx.type_of(f.did).instantiate(tcx, args).skip_normalization();
                    uninhabited_ty(tcx, ft, depth + 1)
                })
            };
            if def.is_enum() {
                !def.variants().is_empty() && def.variants().iter().all(field_uninhabited)
                    || def.variants().is_empty()
            } else if def.is_struct() {
                field_uninhabited(def.non_enum_variant())
            } else {
                false
            }
        }
        _ => false,
    }
}

// TrustedLen is an unstable unsafe trait in core::iter with no lang item
// or diagnostic entry. Discover it once by walking the core crate modules;
// the trait is public, so item_children exposes it.
pub fn trusted_len_def(tcx: TyCtxt<'_>) -> Option<rustc_span::def_id::DefId> {
    use rustc_span::def_id::DefId;
    let core = tcx
        .crates(())
        .iter()
        .copied()
        .find(|&cnum| tcx.crate_name(cnum).as_str() == "core")?;
    let root = DefId {
        krate: core,
        index: rustc_span::def_id::DefIndex::from_u32(0),
    };
    let mut stack = vec![root];
    let mut visited = std::collections::HashSet::new();
    while let Some(module) = stack.pop() {
        if !visited.insert(module) || visited.len() > 2000 {
            continue;
        }
        if !matches!(tcx.def_kind(module), hir::def::DefKind::Mod) {
            continue;
        }
        for child in tcx.module_children(module).iter() {
            let did = child.res.def_id();
            if tcx.def_kind(did) == hir::def::DefKind::Trait
                && tcx.item_name(did).as_str() == "TrustedLen"
                && tcx.crate_name(did.krate).as_str() == "core"
            {
                return Some(did);
            }
            if matches!(tcx.def_kind(did), hir::def::DefKind::Mod) {
                stack.push(did);
            }
        }
    }
    None
}

pub fn str_chars_def(tcx: TyCtxt<'_>) -> Option<rustc_span::def_id::DefId> {
    let method = tcx
        .get_diagnostic_item(rustc_span::Symbol::intern("str_chars"))?;
    let sig = tcx
        .fn_sig(method)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    Some(sig.output().ty_adt_def()?.did())
}

pub fn is_char_indices(tcx: TyCtxt<'_>, id: DefId) -> bool {
    tcx.crate_name(id.krate).as_str() == "core"
        && matches!(tcx.def_path_str(id).as_str(), "std::str::CharIndices" | "core::str::CharIndices")
}

// Indexed Rayon cursors expose only the borrowed slice. Derived formatters
// and read-only methods can inspect that field without cloning the cursor.
pub fn parallel_slice_cursor(tcx: TyCtxt<'_>, id: DefId) -> Option<hir::Mutability> {
    if id.is_local() || tcx.crate_name(id.krate).as_str() != "rayon" {
        return None;
    }
    let access = match tcx.def_path_str(id).as_str() {
        "rayon::slice::IterMut" => hir::Mutability::Mut,
        "rayon::slice::Iter" => hir::Mutability::Not,
        _ => return None,
    };
    let def = tcx.adt_def(id);
    if !def.is_struct() || def.has_dtor(tcx) || def.non_enum_variant().fields.len() != 1 {
        return None;
    }
    let field = def.all_fields().next()?;
    let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
    let valid = match access {
        hir::Mutability::Mut => mutable_slice(ty),
        hir::Mutability::Not => shared_slice(ty),
    };
    valid.then_some(access)
}

pub fn parallel_slice_loan(tcx: TyCtxt<'_>, id: DefId) -> bool {
    parallel_slice_cursor(tcx, id) == Some(hir::Mutability::Mut)
}

// A local record around one mutable slice. Blood stores the live view in the
// field; every other field is plain Copy data, so moving the record moves
// exactly one loan.
pub fn mutable_slice_record(tcx: TyCtxt<'_>, id: DefId) -> bool {
    if !id.is_local() || !matches!(tcx.def_kind(id), hir::def::DefKind::Struct) {
        return false;
    }
    let def = tcx.adt_def(id);
    let env = ty::TypingEnv::post_analysis(tcx, id);
    let mut views = 0;
    !def.has_dtor(tcx)
        && def.all_fields().all(|field| {
            let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
            if mutable_slice(ty) {
                views += 1;
                return true;
            }
            !ty.has_non_region_param()
                && !ty.walk().any(|part| part.as_type().is_some_and(|part| part.is_ref()))
                && tcx.type_is_copy_modulo_regions(env, ty)
        })
        && views == 1
}

pub fn is_chunks_exact_mut(tcx: TyCtxt<'_>, id: DefId) -> bool {
    tcx.crate_name(id.krate).as_str() == "core"
        && matches!(
            tcx.def_path_str(id).as_str(),
            "std::slice::ChunksExactMut" | "core::slice::ChunksExactMut"
        )
}

pub fn is_chunks_exact(tcx: TyCtxt<'_>, id: DefId) -> bool {
    tcx.crate_name(id.krate).as_str() == "core"
        && matches!(
            tcx.def_path_str(id).as_str(),
            "std::slice::ChunksExact" | "core::slice::ChunksExact"
        )
}

pub fn std_iter_adaptor(tcx: TyCtxt<'_>, ty: Ty<'_>) -> Option<&'static str> {
    let def = ty.ty_adt_def()?;
    if !matches!(tcx.crate_name(def.did().krate).as_str(), "core" | "std") {
        return None;
    }
    match tcx.def_path_str(def.did()).as_str() {
        "std::iter::Chain" | "core::iter::Chain" => Some("chain"),
        "std::iter::Cycle" | "core::iter::Cycle" => Some("cycle"),
        "std::iter::Cloned" | "core::iter::Cloned" => Some("cloned"),
        "std::iter::Fuse" | "core::iter::Fuse" => Some("fuse"),
        "std::iter::Peekable" | "core::iter::Peekable" => Some("peekable"),
        "std::iter::Rev" | "core::iter::Rev" => Some("rev"),
        "std::iter::Enumerate" | "core::iter::Enumerate" => Some("enumerate"),
        "std::iter::Skip" | "core::iter::Skip" => Some("skip"),
        "std::iter::Take" | "core::iter::Take" => Some("take"),
        "std::iter::Zip" | "core::iter::Zip" | "std::iter::adapters::zip::Zip"
        | "core::iter::adapters::zip::Zip" => Some("zip"),
        _ => None,
    }
}

pub fn is_std_iter_fuse(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    std_iter_adaptor(tcx, ty) == Some("fuse")
}

pub fn is_std_iter_peekable(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    std_iter_adaptor(tcx, ty) == Some("peekable")
}

// These standard adapters all define `Item` as the inner iterator's item.
// rustc keeps the nested projection rigid in generic code, so reduce exactly
// this identity when recomputing an aggregate's hidden layout parameter.
pub(crate) fn reduce_std_iter_adapter_item_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    mut part: Ty<'tcx>,
) -> Ty<'tcx> {
    while let ty::Alias(_, alias) = part.kind()
        && let ty::AliasTyKind::Projection {
            def_id: projection_item,
        } = alias.kind
        && tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, projection_item)
        && let adapter = alias.args.type_at(0)
        && let ty::Adt(_, adapter_args) = adapter.kind()
        && matches!(
            std_iter_adaptor(tcx, adapter),
            Some("chain" | "cycle" | "fuse" | "peekable" | "rev" | "skip" | "take")
        )
    {
        let inner = adapter_args.type_at(0);
        part = Ty::new_projection(tcx, ty::IsRigid::No, projection_item, [inner]);
    }
    part
}

// IntoIterator requires `IntoIter: Iterator<Item = Self::Item>`. Rustc keeps
// the nested projection rigid in generic callers; reduce exactly that trait
// equality so the existing symbolic associated-type encoding can use it.
fn into_iterator_item_projection<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Alias(_, outer) = ty.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id: item } = outer.kind else {
        return None;
    };
    if !tcx.is_lang_item(tcx.parent(item), crate::LangItem::Iterator)
        || tcx.item_name(item).as_str() != "Item"
    {
        return None;
    }
    let ty::Alias(_, inner) = outer.args.type_at(0).kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id: into_iter } = inner.kind else {
        return None;
    };
    let owner = tcx.parent(into_iter);
    if !tcx.is_diagnostic_item(sym::IntoIterator, owner)
        || tcx.item_name(into_iter).as_str() != "IntoIter"
    {
        return None;
    }
    let item = associated_types(tcx, owner)
        .into_iter()
        .find(|&id| tcx.item_name(id).as_str() == "Item")?;
    Some(Ty::new_projection(
        tcx,
        ty::IsRigid::No,
        item,
        [inner.args.type_at(0)],
    ))
}

// A local opaque iterator has one concrete state type. Use the same
// identity for its Blood representation and for Iterator dispatch.
pub fn reveal_local_iterator<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Ty<'tcx> {
    let ty::Alias(_, alias) = ty.kind() else {
        return ty;
    };
    let ty::AliasTyKind::Opaque { def_id } = alias.kind else {
        return ty;
    };
    let Some(iterator) = tcx.lang_items().iterator_trait() else {
        return ty;
    };
    if !def_id.is_local() {
        return ty;
    }
    let is_iterator = tcx.explicit_item_bounds(def_id)
        .iter_instantiated_copied(tcx, alias.args)
        .any(|clause| {
            let (clause, _) = clause.skip_norm_wip();
            clause.as_trait_clause().is_some_and(|bound| {
                trait_includes(tcx, bound.skip_binder().def_id(), iterator)
            })
        });
    if is_iterator {
        tcx.type_of(def_id).instantiate(tcx, alias.args).skip_normalization()
    } else {
        ty
    }
}

// Opaque iterators are often nested inside a concrete standard adapter
// (`Take<impl Iterator>` or `Zip<_, impl Iterator>`). Revealing only the
// outer type leaves rustc trait resolution stuck at the opaque Self type.
// Rebuild the ordinary type constructors here while replacing every local
// opaque iterator leaf by its single hidden state type. Region erasure is
// irrelevant to this operation; non-type arguments are preserved unchanged.
pub fn reveal_local_iterators_deep<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, depth: usize) -> Ty<'tcx> {
    if depth > 16 {
        return ty;
    }
    let revealed = reveal_local_iterator(tcx, ty);
    if revealed != ty {
        return reveal_local_iterators_deep(tcx, revealed, depth + 1);
    }
    match ty.kind() {
        ty::Adt(def, args) => {
            if !args.iter().any(|arg| arg.as_type().is_some_and(|part| part.has_aliases())) {
                return ty;
            }
            let changed = tcx.mk_args_from_iter(args.iter().map(|arg| {
                if let Some(part) = arg.as_type() {
                    reveal_local_iterators_deep(tcx, part, depth + 1).into()
                } else {
                    arg
                }
            }));
            Ty::new_adt(tcx, *def, changed)
        }
        ty::Ref(region, inner, mutable) => Ty::new_ref(
            tcx,
            *region,
            reveal_local_iterators_deep(tcx, *inner, depth + 1),
            *mutable,
        ),
        ty::Tuple(parts) => Ty::new_tup(
            tcx,
            &parts
                .iter()
                .map(|part| reveal_local_iterators_deep(tcx, part, depth + 1))
                .collect::<Vec<_>>(),
        ),
        _ => ty,
    }
}

pub fn shared_str(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str())
}

// Nested immutable references to immutable text carry no extra mutable state.
// Rebinding such a local can be represented by replacing the owned text copy,
// just as for the direct &str representation.
pub fn nested_shared_str(ty: Ty<'_>) -> bool {
    match ty.kind() {
        ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str() => true,
        ty::Ref(_, inner, hir::Mutability::Not) => nested_shared_str(*inner),
        _ => false,
    }
}

pub fn shared_slice(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if matches!(inner.kind(), ty::Slice(element) if !element.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))))
}

// A mutable slice reference is representable as Blood's mutable slice view:
// writes through the view reach the original storage. Nested references stay
// outside this value representation.
pub fn mutable_slice(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if matches!(inner.kind(), ty::Slice(element) if !element.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))))
}

pub fn mutable_view(_tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    // A vector reference also permits resizing. A slice view cannot offer
    // that operation, so only an actual slice reference is exact here.
    mutable_slice(ty)
}

// A mutable reference to a sized scalar, array element, or type parameter can be represented
// as a one-element mutable slice when its source is already contiguous vector,
// slice, or array storage. The value API is a strict subset, so unsupported
// uses fail instead of diverging.
pub fn mutable_unit(ty: Ty<'_>) -> bool {
    let ty::Ref(_, inner, hir::Mutability::Mut) = ty.kind() else {
        return false;
    };
    matches!(
        inner.kind(),
        ty::Bool
            | ty::Char
            | ty::Int(_)
            | ty::Uint(_)
            | ty::Float(_)
            | ty::Param(_)
            | ty::Array(..)
    ) && !inner.walk().any(|arg| {
        arg.as_type()
            .is_some_and(|ty| ty.is_ref() || matches!(ty.kind(), ty::Dynamic(..) | ty::Foreign(..)))
    })
}

// References are erased in Blood. Recognize a shared slice through any
// immutable reborrow chain so constructor snapshots can restore owned storage.
pub fn shared_slice_through_refs(ty: Ty<'_>) -> bool {
    let mut ty = ty;
    while let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
        ty = *inner;
    }
    matches!(ty.kind(), ty::Slice(element) if !element.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref())))
}

fn scalar_array_element(ty: Ty<'_>) -> Option<Ty<'_>> {
    match *ty.kind() {
        ty::Array(element, _) if element.is_primitive() && !wide_int(element) => Some(element),
        _ => None,
    }
}

// A shared inner reference can be erased along with the outer borrow.
// For &mut &[T; N], require a shared reborrow at every use: rebinding
// *slot would replace the reference, not write to the array.
pub fn nested_array_view<'tcx>(
    tcx: TyCtxt<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    index: usize,
    ty: Ty<'tcx>,
) -> bool {
    let ty::Ref(_, inner, outer) = *ty.kind() else {
        return false;
    };
    if !matches!(inner.kind(), ty::Ref(_, array, hir::Mutability::Not)
        if scalar_array_element(*array).is_some())
    {
        return false;
    }
    if outer == hir::Mutability::Not {
        return true;
    }
    let hir::PatKind::Binding(hir::BindingMode::NONE, binding, _, None) =
        body.params[index].pat.kind
    else {
        return false;
    };
    struct Scan<'tcx> {
        check: &'tcx ty::TypeckResults<'tcx>,
        binding: hir::HirId,
        shared: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            // In `&**slot` the path itself retains the mutable type.
            // Both dereferences are built in for this parameter shape.
            if let hir::ExprKind::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, array) = expr.kind
                && let hir::ExprKind::Unary(hir::UnOp::Deref, reference) = array.kind
                && let hir::ExprKind::Unary(hir::UnOp::Deref, slot) = reference.kind
                && let hir::ExprKind::Path(ref path) = slot.kind
                && self.check.qpath_res(path, slot.hir_id) == hir::def::Res::Local(self.binding)
            {
                return;
            }
            if matches!(expr.kind, hir::ExprKind::Closure(_)) {
                self.shared = false;
            }
            if let hir::ExprKind::Path(ref path) = expr.kind
                && self.check.qpath_res(path, expr.hir_id) == hir::def::Res::Local(self.binding)
                && !matches!(
                    self.check.expr_ty_adjusted(expr).kind(),
                    ty::Ref(_, _, hir::Mutability::Not)
                )
            {
                self.shared = false;
            }
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let mut scan = Scan {
        check: tcx.typeck_body(body.id()),
        binding,
        shared: true,
    };
    hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
    scan.shared
}

// A helper taking &T and observing T only through AsRef<U> can use the
// shared target view as its instantiation when the original implementor has
// the same erased representation as that view. This covers the standard
// transparent text/slice containers without depending on the implementor's
// concrete layout. Never substitute the view if the helper can observe T's
// layout or another trait impl.
pub fn shared_as_ref_view<'tcx>(
    tcx: TyCtxt<'tcx>,
    target: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<ty::GenericArgsRef<'tcx>> {
    let [arg] = args.as_slice() else { return None };
    let actual = arg.as_type()?;
    if tcx.def_kind(target) != hir::def::DefKind::Fn || tcx.generics_of(target).count() != 1 {
        return None;
    }
    let mut view = None;
    for clause in tcx.param_env(target).caller_bounds() {
        let bound = clause.as_trait_clause()?.skip_binder();
        if tcx.is_lang_item(bound.def_id(), crate::LangItem::Sized) {
            continue;
        }
        if !tcx.is_diagnostic_item(sym::AsRef, bound.def_id())
            || !matches!(bound.trait_ref.args.type_at(0).kind(), ty::Param(_))
        {
            return None;
        }
        let candidate = bound.trait_ref.args.type_at(1);
        if candidate.has_non_region_param() {
            return None;
        }
        if view.is_some_and(|view| view != candidate) {
            return None;
        }
        view = Some(candidate);
    }
    let view = view?;
    let viewable = match *view.kind() {
        ty::Str => true,
        ty::Slice(element) => element.is_primitive() && !wide_int(element),
        _ => false,
    };
    if !viewable {
        return None;
    }
    // Shared references around a transparent standard container erase to the
    // same value in Blood. Cow has a different representation, but its
    // supported read conversion is inserted at the rewritten call boundary.
    // User implementors stay on the conservative witness path: even when
    // their AsRef result has the same type, their representation is not the
    // target view.
    let mut source = actual;
    while let ty::Ref(_, inner, hir::Mutability::Not) = source.kind() {
        source = *inner;
    }
    let transparent = match *view.kind() {
        ty::Str => {
            source.is_str()
                || cow_str(tcx, source)
                || source
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
                || matches!(source.kind(), ty::Adt(def, args)
                    if def.is_box() && args.type_at(0).is_str())
        }
        ty::Slice(element) => match *source.kind() {
            ty::Slice(source_element) => source_element == element,
            ty::Array(source_element, _) => source_element == element,
            ty::Adt(def, args)
                if tcx.is_diagnostic_item(sym::Vec, def.did()) && args.len() >= 1 =>
            {
                args.type_at(0) == element
            }
            ty::Adt(def, args) if def.is_box() => {
                matches!(
                    args.type_at(0).kind(),
                    ty::Slice(source_element) if *source_element == element
                )
            }
            _ => {
                cow_byte_slice(tcx, source)
                    && matches!(
                        view.kind(),
                        ty::Slice(element)
                            if matches!(element.kind(), ty::Uint(ty::UintTy::U8))
                    )
            }
        },
        _ => false,
    };
    if !transparent {
        return None;
    }
    let sig = tcx
        .fn_sig(target)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let [input] = sig.inputs() else { return None };
    if !matches!(input.kind(), ty::Ref(_, t, hir::Mutability::Not) if matches!(t.kind(), ty::Param(_)))
        || sig.output().has_non_region_param()
    {
        return None;
    }
    let body = tcx.hir_maybe_body_owned_by(target.expect_local())?;
    let hir::PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = body.params[0].pat.kind
    else {
        return None;
    };
    struct Uses<'tcx> {
        tcx: TyCtxt<'tcx>,
        check: &'tcx ty::TypeckResults<'tcx>,
        binding: hir::HirId,
        view: Ty<'tcx>,
        found: bool,
        valid: bool,
    }
    impl<'tcx> hir::intravisit::Visitor<'tcx> for Uses<'tcx> {
        fn visit_expr(&mut self, expr: &'tcx hir::Expr<'tcx>) {
            if let hir::ExprKind::MethodCall(_, receiver, [], _) = expr.kind
                && let hir::ExprKind::Path(ref path) = receiver.kind
                && self.check.qpath_res(path, receiver.hir_id) == hir::def::Res::Local(self.binding)
                && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
                && self
                    .tcx
                    .trait_of_assoc(method)
                    .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::AsRef, tr))
                && self.check.expr_ty(expr).peel_refs() == self.view
            {
                self.found = true;
                return;
            }
            if self.check.expr_ty(expr).has_non_region_param()
                || self.check.node_args(expr.hir_id).has_non_region_param()
                || matches!(
                    expr.kind,
                    hir::ExprKind::Closure(_) | hir::ExprKind::ConstBlock(_)
                )
            {
                self.valid = false;
                return;
            }
            hir::intravisit::walk_expr(self, expr);
        }
    }
    let mut uses = Uses {
        tcx,
        check: tcx.typeck_body(body.id()),
        binding,
        view,
        found: false,
        valid: true,
    };
    hir::intravisit::Visitor::visit_expr(&mut uses, body.value);
    if !uses.valid || !uses.found {
        return None;
    }
    let view = Ty::new_imm_ref(tcx, tcx.lifetimes.re_erased, view);
    Some(tcx.mk_args(&[view.into()]))
}

pub fn maybe_uninit_u8<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    matches!(
        ty.kind(),
        ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), crate::LangItem::MaybeUninit)
                && args.type_at(0) == tcx.types.u8
    )
}

pub fn array_len<'tcx>(tcx: TyCtxt<'tcx>, size: ty::Const<'tcx>) -> Option<u64> {
    if size.has_non_region_param() {
        return None;
    }
    size.try_to_target_usize(tcx).or_else(|| {
        tcx.try_normalize_erasing_regions(
            ty::TypingEnv::fully_monomorphized(),
            ty::Unnormalized::new_wip(size),
        )
        .ok()?
        .try_to_target_usize(tcx)
    })
}

pub fn ident(raw: impl ToString) -> String {
    let name = raw.to_string();
    if name.starts_with(|c: char| c.is_ascii_digit()) {
        return format!("field{name}");
    }
    match name.as_str() {
        "self" => "this".into(),
        "namespace" | "recur" | "region" | "fn" | "pub" | "priv" | "move" | "mut" | "view"
        | "let" | "test" | "type" | "match" | "is" | "in" | "as" | "fail" | "fails" | "try"
        | "catch" | "service" | "needs" | "provide" | "defer" | "assert" | "requires"
        | "ensures" | "dyn" | "impl" | "trait" | "const" | "struct" | "enum" | "for" | "loop"
        | "return" | "break" | "continue" | "if" | "else" | "while" | "true" | "false" => {
            format!("r#{name}")
        }
        _ => name,
    }
}

pub fn type_param_name(name: impl ToString, index: u32) -> String {
    let raw = name.to_string();
    if raw == rustc_span::kw::SelfUpper.as_str() {
        return "BaSelf".into();
    }
    if raw.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
        ident(raw)
    } else {
        format!("BaImpl{index}")
    }
}

pub fn projection_owner_name(name: impl ToString, index: u32) -> String {
    if name.to_string() == rustc_span::kw::SelfUpper.as_str() {
        "Self".into()
    } else {
        type_param_name(name, index)
    }
}

pub fn result_parts<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
    if let ty::Adt(def, args) = ty.kind()
        && tcx.is_diagnostic_item(sym::Result, def.did())
    {
        return Some((args.type_at(0), args.type_at(1)));
    }
    None
}

// Resolve public exports from the Iterator lang item's defining module tree.
// This includes reexports and imports under another name at the call site.
pub(crate) fn iter_export(tcx: TyCtxt<'_>, name: &str) -> Option<DefId> {
    let root = tcx.lang_items().iterator_trait()?.krate.as_def_id();
    if root.is_local() {
        return None;
    }
    let export = |module, name: &str| {
        tcx.module_children(module)
            .iter()
            .find(|child| child.ident.name.as_str() == name)
            .and_then(|child| child.res.opt_def_id())
    };
    export(export(root, "iter")?, name)
}

pub(crate) fn extend_method(tcx: TyCtxt<'_>, method: DefId) -> bool {
    let Some(owner) = tcx.trait_of_assoc(method) else { return false };
    // Extend has a single required method. Its provided methods (including
    // extend_one) are distinct operations with potentially different effects.
    !owner.is_local()
        && !tcx.defaultness(method).has_value()
        && Some(owner) == iter_export(tcx, "Extend")
}

// Resolve the trait from Iterator::rev's own bound. The call site may
// use a blanket implementation on a reborrow rather than on the cursor.
pub(crate) fn reverse_iterator_trait(tcx: TyCtxt<'_>, method: DefId) -> Option<DefId> {
    tcx.explicit_clauses_of(method).clauses.iter()
        .filter_map(|(clause, _)| clause.as_trait_clause())
        .map(|bound| bound.skip_binder().def_id())
        .find(|tr| {
            tcx.crate_name(tr.krate).as_str() == "core"
                && tcx.item_name(*tr).as_str() == "DoubleEndedIterator"
        })
}

// Rev<&mut I>::try_fold forwards to I::try_rfold for a sized I.
// Both the reborrow and the reduction must be the inherited defaults.
pub(crate) fn reversed_reborrow<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &ty::TypeckResults<'tcx>,
    terminal: DefId,
    rev: &'tcx hir::Expr<'tcx>,
) -> Option<(&'tcx hir::Expr<'tcx>, DefId, DefId)> {
    let hir::ExprKind::MethodCall(_, borrow, [], _) = rev.kind else { return None };
    let hir::ExprKind::MethodCall(_, base, [], _) = borrow.kind else { return None };
    let rev_method = check.type_dependent_def_id(rev.hir_id)?;
    let by_ref = check.type_dependent_def_id(borrow.hir_id)?;
    let iterator = tcx.lang_items().iterator_trait()?;
    if tcx.trait_of_assoc(by_ref) != Some(iterator) || tcx.item_name(by_ref).as_str() != "by_ref" {
        return None;
    }
    let cursor = check.node_args(borrow.hir_id).type_at(0);
    let mutable_cursor = |value: Ty<'tcx>| {
        matches!(value.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == cursor)
    };
    if [terminal, rev_method].iter().any(|&m| tcx.trait_of_assoc(m) != Some(iterator))
        || tcx.item_name(terminal).as_str() != "find_map"
        || tcx.item_name(rev_method).as_str() != "rev"
        || !(matches!(cursor.kind(), ty::Param(_)) || enumerate_cursor_inner(tcx, cursor).is_some())
        || !(check.expr_ty(base) == cursor || mutable_cursor(check.expr_ty(base)))
        || !mutable_cursor(check.expr_ty_adjusted(base))
        || !mutable_cursor(check.expr_ty(borrow))
        || check.node_args(rev.hir_id).type_at(0) != check.expr_ty(borrow)
    {
        return None;
    }
    Some((base, reverse_iterator_trait(tcx, rev_method)?, by_ref))
}

pub(crate) fn exact_size_iterator(tcx: TyCtxt<'_>) -> Option<DefId> {
    iter_export(tcx, "ExactSizeIterator")
}

// A wrapper returning Once<T> or Option<T> can have effects. Only erase
// direct constructors and keep the two source types distinct for dispatch.
pub(crate) fn extend_singleton<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &ty::TypeckResults<'tcx>,
    method: DefId,
    args: &'tcx [hir::Expr<'tcx>],
) -> Option<(&'tcx hir::Expr<'tcx>, &'static str)> {
    let [source] = args else { return None };
    let hir::ExprKind::Call(fun, [item]) = source.kind else { return None };
    let ty::FnDef(ctor, _) = *check.expr_ty(fun).kind() else { return None };
    if !matches!(fun.kind, hir::ExprKind::Path(_))
        || !check.expr_adjustments(source).is_empty()
        || !check.expr_adjustments(item).is_empty()
        || !extend_method(tcx, method)
    {
        return None;
    }
    if tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome) {
        Some((item, "BaExtendSome"))
    } else {
        (iter_export(tcx, "once")? == ctor).then_some((item, "BaExtendOnce"))
    }
}

// The standard Enumerate adapter exposes the inner iterator as its first
// type argument, a concrete state representation rather than a
// structurally guessed user type.
pub fn enumerate_cursor_inner<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if tcx.crate_name(def.did().krate).as_str() != "core"
        || !matches!(
            tcx.def_path_str(def.did()).as_str(),
            "std::iter::Enumerate" | "core::iter::Enumerate"
        )
    {
        return None;
    }
    args.types().next()
}

// Definition paths keep traits that share a name distinct.
pub fn trait_name(tcx: TyCtxt<'_>, id: DefId) -> String {
    let path = tcx.def_path_str(id).replace("::", "_");
    format!("BaTrait_{path}")
}

// usize/isize erase to u64/i64 and char to u32, so trait type arguments and
// implementors are compared after token erasure.
fn erased_tokens(ty: Ty<'_>) -> String {
    let raw = ty.to_string();
    let mut out = String::with_capacity(raw.len());
    let mut word = String::new();
    let flush = |word: &mut String, out: &mut String| {
        if word.is_empty() {
            return;
        }
        out.push_str(match word.as_str() {
            "usize" => "u64",
            "isize" => "i64",
            "char" => "u32",
            other => other,
        });
        word.clear();
    };
    for c in raw.chars() {
        if c.is_ascii_alphanumeric() {
            word.push(c);
        } else {
            flush(&mut word, &mut out);
            out.push(c);
        }
    }
    flush(&mut word, &mut out);
    out
}

// Blood admits at most one impl of a trait for each Self type, whatever the
// trait type arguments. Witness shapes of a trait in the crate:
// - collision: two concrete local impls share the erased implementor with
//   distinct type arguments, so both cannot materialize in Blood;
// - multi-instance: one type parameter requires the trait at two distinct
//   type argument tuples, which no single Blood implementor can satisfy;
// - parametric: a required type argument is itself a type parameter, which
//   the per-instance method shape cannot declare.
// The parameterized form is dropped only for traits that need the per
// instance shape and give up nothing parametric for it.
fn trait_has_impl_collision(tcx: TyCtxt<'_>, tr: DefId) -> bool {
    let mut implementors: HashMap<String, HashSet<Vec<String>>> = HashMap::new();
    for imp in tcx.all_impls(tr) {
        if !imp.is_local() {
            continue;
        }
        let tr_ref = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        let self_ty = tr_ref.self_ty();
        if self_ty.has_non_region_param() {
            continue;
        }
        let arguments: Vec<String> = tr_ref
            .args
            .iter()
            .skip(1)
            .map(|arg| arg.as_type().map(erased_tokens).unwrap_or_default())
            .collect();
        implementors
            .entry(erased_tokens(self_ty))
            .or_default()
            .insert(arguments);
    }
    implementors.values().any(|set| set.len() > 1)
}

// Blood accepts one implementation of a trait per type, so a parameter bound
// by `Tr<A> + Tr<B>` has no witness while the trait keeps its parameters.
pub fn repeated_parameterized_bound(types: &Types<'_>, id: DefId) -> bool {
    let tcx = types.tcx;
    let mut bounds: Vec<(u32, DefId, Vec<String>)> = Vec::new();
    let mut current = Some(id);
    while let Some(item) = current {
        let explicit = tcx.explicit_clauses_of(item);
        for (clause, _) in explicit.clauses {
            if let Some(bound) = clause.as_trait_clause().map(|bound| bound.skip_binder())
                && let ty::Param(param) = bound.self_ty().kind()
                && types.encodes_trait_type_parameters(bound.def_id())
            {
                let arguments = bound
                    .trait_ref
                    .args
                    .types()
                    .skip(1)
                    .map(erased_tokens)
                    .collect();
                bounds.push((param.index, bound.def_id(), arguments));
            }
        }
        current = explicit.parent;
    }
    bounds
        .iter()
        .enumerate()
        .any(|(at, (param, tr, arguments))| {
            bounds[at + 1..].iter().any(|(other, other_tr, others)| {
                param == other && tr == other_tr && arguments != others
            })
        })
}

fn trait_requirement_shapes(tcx: TyCtxt<'_>, tr: DefId) -> (bool, bool) {
    let mut multi_instance = trait_has_impl_collision(tcx, tr);
    let mut parametric = false;
    for owner in tcx.hir_body_owners() {
        let owner = owner.to_def_id();
        // Method clauses live on the surrounding impl or trait: walk the
        // parent chain so `impl<T, U: CastInto<T>>` counts as a parametric
        // use of the trait.
        let mut clauses = Vec::new();
        let mut current = Some(owner);
        while let Some(item) = current {
            let explicit = tcx.explicit_clauses_of(item);
            clauses.extend(explicit.clauses.iter().map(|(clause, _)| *clause));
            current = explicit.parent;
        }
        let bounds: Vec<_> = clauses
            .iter()
            .filter_map(|clause| clause.as_trait_clause())
            .map(|bound| bound.skip_binder())
            .filter(|bound| bound.def_id() == tr)
            .collect();
        for bound in &bounds {
            let ty::Param(param) = bound.self_ty().kind() else {
                continue;
            };
            let arguments: Vec<String> = bound
                .trait_ref
                .args
                .iter()
                .skip(1)
                .map(|arg| arg.as_type().map(erased_tokens).unwrap_or_default())
                .collect();
            if bound
                .trait_ref
                .args
                .iter()
                .skip(1)
                .filter_map(|arg| arg.as_type())
                .any(|ty| ty.has_non_region_param())
            {
                parametric = true;
            }
            for other in &bounds {
                let ty::Param(other_param) = other.self_ty().kind() else {
                    continue;
                };
                if other_param.index != param.index {
                    continue;
                }
                let other_arguments: Vec<String> = other
                    .trait_ref
                    .args
                    .iter()
                    .skip(1)
                    .map(|arg| arg.as_type().map(erased_tokens).unwrap_or_default())
                    .collect();
                if arguments != other_arguments {
                    multi_instance = true;
                }
            }
        }
    }
    (multi_instance, parametric)
}

pub const ASREF_SLICE_WITNESS: &str = "BaTrait_std_convert_AsRefSlice";

// Generic slice-valued AsRef targets cannot share the flattened
// concrete-target witness: the element type is itself a caller parameter.
// They use a separate witness parameterized by the whole target slice,
// while concrete targets keep the historical flattened rows. The element
// shape is inspected with rustc data so lifetimes, const arguments and
// unsupported composites never collapse distinct Rust types into one row.
pub fn structural_slice_element(ty: Ty<'_>) -> bool {
    match ty.kind() {
        ty::Bool
        | ty::Char
        | ty::Int(_)
        | ty::Uint(_)
        | ty::Float(_)
        | ty::Str
        | ty::Param(_) => true,
        ty::Array(inner, _) | ty::Slice(inner) => structural_slice_element(*inner),
        ty::Tuple(fields) => fields.iter().all(|field| structural_slice_element(field)),
        ty::Adt(_, args) => {
            args.iter().all(|argument| matches!(argument.kind(), ty::GenericArgKind::Type(_)))
                && args.types().all(|inner| structural_slice_element(inner))
        }
        _ => false,
    }
}

pub fn asref_slice_target<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<Ty<'tcx>> {
    if !tcx.is_diagnostic_item(rustc_span::sym::AsRef, owner) {
        return None;
    }
    let target = args.get(1)?.as_type()?;
    matches!(target.kind(), ty::Slice(element) if structural_slice_element(*element))
        .then_some(target)
}

pub fn encodes_trait_type_parameters(tcx: TyCtxt<'_>, tr: DefId) -> bool {
    // An external conversion can return a trait parameter directly. Keep
    // that parameter in the witness so distinct outputs stay distinct.
    let returns_trait_parameter = || {
        let generics = tcx.generics_of(tr);
        generics.count() > 1 && tcx.associated_items(tr).in_definition_order().any(|item| {
            item.is_fn() && matches!(
                tcx.fn_sig(item.def_id).instantiate_identity().skip_binder().output().kind(),
                ty::Param(param) if param.index != 0 && (param.index as usize) < generics.count()
            )
        })
    };
    (tr.is_local()
        || tcx.is_diagnostic_item(rustc_span::sym::From, tr)
        || tcx.is_diagnostic_item(rustc_span::sym::Into, tr)
        || returns_trait_parameter())
        // With only Self there is exactly one (empty) argument tuple.
        && (tcx.generics_of(tr).count() == 1 || {
            let (multi_instance, parametric) = trait_requirement_shapes(tcx, tr);
            !multi_instance || parametric
        })
}

fn opaque_trait_return(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Alias(_, alias)
        if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
            if tcx.is_impl_trait_in_trait(def_id)))
}

pub fn contains_opaque_trait_return(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    ty.has_aliases()
        && ty.walk().filter_map(|arg| arg.as_type()).any(|part| opaque_trait_return(tcx, part))
}

pub fn associated_types(tcx: TyCtxt<'_>, tr: DefId) -> Vec<DefId> {
    fn direct(tcx: TyCtxt<'_>, tr: DefId) -> Vec<DefId> {
        tcx.associated_items(tr)
            .in_definition_order()
            // rustc also lists opaque returns of trait methods as associated
            // types. They have no name and cannot be Blood witness parameters.
            .filter(|item| {
                item.is_type()
                    && !item.is_impl_trait_in_trait()
                    && tcx.generics_of(item.def_id).own_params.is_empty()
            })
            .map(|item| item.def_id)
            .collect()
    }
    fn inherited(tcx: TyCtxt<'_>, tr: DefId, seen: &mut HashSet<DefId>, out: &mut Vec<DefId>) {
        if !seen.insert(tr) {
            return;
        }
        for parent in tcx.supertrait_def_ids(tr) {
            for item in direct(tcx, parent) {
                if !out
                    .iter()
                    .any(|old| tcx.item_name(*old) == tcx.item_name(item))
                {
                    out.push(item);
                }
            }
            inherited(tcx, parent, seen, out);
        }
    }
    fn used_projections(ty: Ty<'_>, out: &mut HashSet<DefId>) {
        for arg in ty.walk() {
            let Some(ty) = arg.as_type() else {
                continue;
            };
            if let ty::Alias(_, alias) = ty.kind()
                && let ty::AliasTyKind::Projection { def_id } = alias.kind
                && matches!(alias.args.type_at(0).kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
            {
                out.insert(def_id);
            }
        }
    }
    let mut out = direct(tcx, tr);
    let mut available = Vec::new();
    inherited(tcx, tr, &mut HashSet::new(), &mut available);
    if available.is_empty() {
        return out;
    }
    let mut used = HashSet::new();
    for item in tcx.associated_items(tr).in_definition_order() {
        match item.kind {
            ty::AssocKind::Fn { .. } => {
                let sig = tcx.liberate_late_bound_regions(
                    item.def_id,
                    tcx.fn_sig(item.def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                );
                for ty in sig.inputs_and_output.iter() {
                    used_projections(ty, &mut used);
                }
            }
            ty::AssocKind::Const { .. } => {
                used_projections(
                    tcx.type_of(item.def_id)
                        .instantiate_identity()
                        .skip_norm_wip(),
                    &mut used,
                );
            }
            _ => {}
        }
    }
    for item in available {
        if used.contains(&item)
            && !out
                .iter()
                .any(|old| tcx.item_name(*old) == tcx.item_name(item))
        {
            out.push(item);
        }
    }
    out
}

pub fn trait_includes(tcx: TyCtxt<'_>, tr: DefId, ancestor: DefId) -> bool {
    fn visit(
        tcx: TyCtxt<'_>,
        tr: DefId,
        ancestor: DefId,
        seen: &mut std::collections::HashSet<DefId>,
    ) -> bool {
        tr == ancestor
            || seen.insert(tr)
                && tcx
                    .supertrait_def_ids(tr)
                    .any(|parent| visit(tcx, parent, ancestor, seen))
    }
    visit(tcx, tr, ancestor, &mut std::collections::HashSet::new())
}

pub fn projection_name(tcx: TyCtxt<'_>, owner: impl ToString, id: DefId) -> String {
    format!("{}_{}", owner.to_string(), tcx.item_name(id))
}

pub fn copy_bound(tcx: TyCtxt<'_>, tr: DefId) -> bool {
    tcx.is_lang_item(tr, crate::LangItem::Copy)
        || tcx
            .supertrait_def_ids(tr)
            .any(|parent| tcx.is_lang_item(parent, crate::LangItem::Copy))
}

pub fn projection_copy(tcx: TyCtxt<'_>, id: DefId) -> bool {
    let args = ty::GenericArgs::identity_for_item(tcx, id);
    tcx.explicit_item_bounds(id)
        .iter_instantiated_copied(tcx, args)
        .any(|clause| {
            let (clause, _) = clause.skip_norm_wip();
            clause
                .as_trait_clause()
                .is_some_and(|bound| trait_copy_closed(tcx, bound.skip_binder().def_id(), 0))
        })
}

// A trait bound carries Copy when Copy appears anywhere in its supertrait
// closure: the implementor must then be Copy regardless of which intermediate
// trait named the requirement.
fn trait_copy_closed(tcx: TyCtxt<'_>, id: DefId, depth: u32) -> bool {
    depth <= 8
        && (copy_bound(tcx, id)
            || tcx
                .supertrait_def_ids(id)
                .any(|parent| trait_copy_closed(tcx, parent, depth + 1)))
}

pub fn cow_str<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty::Adt(def, args) = ty.kind() else {
        return false;
    };
    tcx.is_diagnostic_item(sym::Cow, def.did())
        && args.types().next().is_some_and(|inner| inner.is_str())
}

// Cow over an open type parameter. With no local ToOwned impl every Sized
// instance owns its own type, and str keeps the same text in both variants.
pub fn cow_param<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    let inner = args.types().next()?;
    let owner = tcx.get_diagnostic_item(rustc_span::Symbol::intern("ToOwned"))?;
    (tcx.is_diagnostic_item(sym::Cow, def.did())
        && matches!(inner.kind(), ty::Param(_))
        && !tcx.all_impls(owner).any(|imp| imp.is_local()))
    .then_some(inner)
}

// The writer of a formatting function: a Formatter, or the dyn fmt::Write it
// unsizes to. Both only append text, and callers own the buffer.
pub fn fmt_sink(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    let id = match ty.kind() {
        ty::Adt(def, _) => def.did(),
        ty::Dynamic(..) => match dynamic(ty) {
            Some(id) => id,
            None => return false,
        },
        _ => return false,
    };
    matches!(
        tcx.def_path_str(id).as_str(),
        "core::fmt::Formatter" | "std::fmt::Formatter" | "core::fmt::Write" | "std::fmt::Write"
    )
}

pub fn fmt_sink_signature<'tcx>(tcx: TyCtxt<'tcx>, sig: ty::FnSig<'tcx>) -> bool {
    sig.inputs().len() == 2
        && matches!(sig.inputs()[0].kind(), ty::Ref(_, _, hir::Mutability::Not))
        && matches!(sig.inputs()[1].kind(), ty::Ref(_, sink, hir::Mutability::Mut) if fmt_sink(tcx, *sink))
        && matches!(
            result_parts(tcx, sig.output()),
            Some((value, error)) if value.is_unit()
                && matches!(error.kind(), ty::Adt(def, _)
                    if matches!(tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error"))
        )
}

pub fn cow_byte_slice<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty::Adt(def, args) = ty.kind() else {
        return false;
    };
    tcx.is_diagnostic_item(sym::Cow, def.did())
        && args.types().next().is_some_and(
            |inner| matches!(inner.kind(), ty::Slice(element) if *element == tcx.types.u8),
        )
}

// Valid Rust executions only construct nonzero values of these transparent
// wrappers; the supported constructors preserve that invariant in Blood.
pub fn nonzero_primitive<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if tcx.is_diagnostic_item(rustc_span::sym::NonZero, def.did()) && args.type_at(0).is_integral() {
        return Some(args.type_at(0));
    }
    None
}

pub fn dynamic(ty: Ty<'_>) -> Option<DefId> {
    if let ty::Dynamic(preds, ..) = ty.peel_refs().kind() {
        return preds.principal().map(|p| p.def_id());
    }
    None
}

fn tcx_is_cell(tcx: TyCtxt<'_>, id: rustc_span::def_id::DefId) -> bool {
    tcx.is_diagnostic_item(sym::Cell, id)
        || tcx.is_diagnostic_item(sym::RefCell, id)
        || tcx.is_lang_item(id, crate::LangItem::UnsafeCell)
}

fn tcx_type_is_copy<'tcx>(tcx: TyCtxt<'tcx>, env: ty::TypingEnv<'tcx>, value: Ty<'tcx>) -> bool {
    tcx.type_is_copy_modulo_regions(env, value)
}

pub(crate) fn replace_type_token(ty: &str, token: &str, replacement: &str) -> String {
    let mut out = String::new();
    let mut part = String::new();
    let flush = |part: &mut String, out: &mut String| {
        if part == token {
            out.push_str(replacement);
        } else {
            out.push_str(part);
        }
        part.clear();
    };
    for c in ty.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            part.push(c);
        } else {
            flush(&mut part, &mut out);
            out.push(c);
        }
    }
    flush(&mut part, &mut out);
    out
}

pub struct ChunkSource {
    pub wrapper: DefId,
    pub constructor: hir::HirId,
    pub input: usize,
}

pub struct Types<'tcx> {
    pub mutable_chunk_sources: HashMap<DefId, ChunkSource>,
    pub parameterized_traits: RefCell<HashMap<DefId, bool>>,
    pub boxed_callbacks: HashMap<(DefId, rustc_span::Symbol), crate::lower::BoxedCallback>,
    pub key_tables: HashSet<(DefId, rustc_span::Symbol)>,
    pub narrowed_slices: HashSet<(DefId, rustc_span::Symbol)>,
    pub variant_slots: HashMap<rustc_span::def_id::DefId, crate::program::variant_slot::SlotMethod<'tcx>>,
    pub map_entries: HashMap<(Ty<'tcx>, Ty<'tcx>), crate::program::map_entry::SlotOwner<'tcx>>,
    pub owned_table_records: HashSet<DefId>,
    pub visit_set: Option<String>,
    pub map_trees: HashMap<DefId, MapTree>,
    pub vector_trees: HashMap<DefId, VectorTree>,
    pub binary_trees: HashMap<DefId, BinaryTree>,
    pub chain_iters: HashMap<DefId, owned_chain::ChainIter<'tcx>>,
    pub owned_chains: HashMap<DefId, owned_chain::Chain<'tcx>>,
    pub views: HashMap<DefId, views::View>,
    pub enum_views: HashMap<DefId, String>,
    pub initial_records: HashMap<DefId, String>,
    pub imported_crates: HashSet<hir::def_id::CrateNum>,
    pub imported_functions: HashSet<DefId>,
    pub imported_cow: Option<String>,
    pub imported_boxes: HashMap<DefId, crate::lower::BoxReceiver>,
    pub imported_variants: HashMap<DefId, String>,
    pub opaque_error_payloads: RefCell<Option<BTreeMap<String, String>>>,
    pub cow_param_used: std::cell::Cell<bool>,
    pub io_error_used: std::cell::Cell<bool>,
    pub any_error_used: std::cell::Cell<bool>,
    pub cow_str_used: std::cell::Cell<bool>,
    pub cow_bytes_used: std::cell::Cell<bool>,
    pub fmt_radix_used: std::cell::Cell<bool>,
    pub fmt_arguments_used: std::cell::Cell<bool>,
    pub io_fmt_arguments_used: std::cell::Cell<bool>,
    pub panic_location_used: std::cell::Cell<bool>,
    pub helpers: RefCell<BTreeSet<String>>,
    pub witness_declarations: RefCell<BTreeMap<String, String>>,
    // Associated types declared as parameters of the current function.
    pub projections: RefCell<BTreeSet<String>>,
    pub nested_projections: RefCell<HashMap<Ty<'tcx>, (Option<DefId>, String)>>,
    pub projection_types: RefCell<std::collections::BTreeMap<String, String>>,
    // Exact associated-type equalities in the current Rust caller, printed
    // using the projection because operation witnesses use that namespace.
    pub projection_substitutions: RefCell<Vec<(String, String)>>,
    // Synthetic implementor parameters for erased mutable trait objects in
    // the function currently being lowered, keyed by the object's principal.
    pub object_names: RefCell<HashMap<DefId, String>>,
    pub mutable_loan_args: std::cell::Cell<bool>,
    pub typing_env: RefCell<Option<ty::TypingEnv<'tcx>>>,
    // Normalization-only environment: never cleared by copy relaxation,
    // since projection equality is independent of assumed Copy.
    pub norm_env: RefCell<Option<ty::TypingEnv<'tcx>>>,
    pub external_definitions: RefCell<HashMap<DefId, String>>,
    pub external_validating: RefCell<HashSet<DefId>>,
    pub tcx: TyCtxt<'tcx>,
    pub names: HashMap<DefId, String>,
    pub implementations: HashMap<DefId, Vec<DefId>>,
    // Traits used through shared, static handles in mutable global slots.
    pub global_objects: HashMap<DefId, DefId>,
    pub trait_implementations: HashMap<DefId, Vec<DefId>>,
    pub all_trait_impls: HashMap<DefId, Vec<DefId>>,
    // Private unsafe functions whose raw mutable scalar parameters are
    // proven write-only out-parameters at every closed direct call site.
    pub unsafe_outparams: HashMap<DefId, BTreeSet<usize>>,
}

impl<'tcx> Types<'tcx> {
    // Signature inference revisits the same trait for many functions and
    // instances. Its witness shape depends only on this crate's rustc data.
    pub fn encodes_trait_type_parameters(&self, tr: DefId) -> bool {
        *self.parameterized_traits
            .borrow_mut()
            .entry(tr)
            .or_insert_with(|| encodes_trait_type_parameters(self.tcx, tr))
    }

    // A private trait cannot gain downstream implementations. When every
    // implementation rustc resolves in this crate is concrete, positive and
    // Copy, a type parameter known to implement that trait is Copy too. This
    // is a closed-world rustc coherence fact, not a property inferred from
    // the trait or crate name.
    pub fn closed_copy_param(
        &self,
        id: DefId,
        index: u32,
        name: rustc_span::Symbol,
    ) -> bool {
        let tcx = self.tcx;
        let mut candidates = Vec::new();
        if name == rustc_span::kw::SelfUpper
            && let Some(owner) = tcx.trait_of_assoc(id)
        {
            candidates.push(owner);
        }
        for clause in tcx.param_env(id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            let tr = bound.skip_binder();
            if matches!(tr.self_ty().kind(), ty::Param(param) if param.index == index) {
                candidates.push(tr.def_id());
            }
        }
        candidates.into_iter().any(|owner| {
            if !owner.is_local()
                || tcx.trait_is_auto(owner)
                || tcx.generics_of(owner).count() != 1
                || tcx
                    .effective_visibilities(())
                    .is_exported(owner.expect_local())
            {
                return false;
            }
            let Some(impls) = self.all_trait_impls.get(&owner) else {
                return false;
            };
            !impls.is_empty()
                && impls.iter().all(|&imp| {
                    if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                        || tcx.generics_of(imp).count() != 0
                    {
                        return false;
                    }
                    let implementor = tcx
                        .impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .self_ty();
                    !implementor.has_non_region_param()
                        && tcx.type_is_copy_modulo_regions(
                            ty::TypingEnv::fully_monomorphized(),
                            implementor,
                        )
                })
        })
    }

    // A parameter bounded by a trait sealed behind a crate-private supertrait
    // can only instantiate to that seal's concrete implementations. When all
    // of them are scalar values, copying the parameter is bitwise and has no
    // implementation-specific behavior. This is a rustc coherence proof, not
    // a syntactic check for a trait or type name.
    pub fn sealed_scalar_trait(&self, owner: DefId) -> bool {
        let tcx = self.tcx;
        let scalar = |ty: Ty<'_>| {
            (ty.is_numeric() || ty.is_bool()) && !crate::types::wide_int(ty)
        };
        let mut traits = vec![owner];
        traits.extend(tcx.supertrait_def_ids(owner));
        traits.into_iter().any(|seal| {
            if !seal.is_local()
                || tcx
                    .effective_visibilities(())
                    .is_exported(seal.expect_local())
            {
                return false;
            }
            let Some(impls) = self.all_trait_impls.get(&seal) else {
                return false;
            };
            !impls.is_empty()
                && impls.iter().all(|&imp| {
                    if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                        || tcx.generics_of(imp).count() != 0
                    {
                        return false;
                    }
                    let implementor = tcx
                        .impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .self_ty();
                    !implementor.has_non_region_param() && scalar(implementor)
                })
        })
    }

    pub fn sealed_scalar_param(&self, id: DefId, index: u32) -> bool {
        let tcx = self.tcx;
        tcx.param_env(id).caller_bounds().any(|clause| {
            let Some(bound) = clause.as_trait_clause() else {
                return false;
            };
            let tr = bound.skip_binder();
            matches!(tr.self_ty().kind(), ty::Param(param) if param.index == index)
                && tr.def_id().is_local()
                && self.sealed_scalar_trait(tr.def_id())
        })
    }

    // A projection can inherit a closed scalar bound from the associated
    // type declaration itself (`type Subpixel: SealedPrimitive`). Inspect
    // that rustc clause instead of trusting an open Copy bound.
    pub fn sealed_scalar_type(&self, ty: Ty<'tcx>) -> bool {
        let scalar = |ty: Ty<'_>| {
            (ty.is_numeric() || ty.is_bool()) && !crate::types::wide_int(ty)
        };
        if scalar(ty) {
            return true;
        }
        let ty::Alias(_, alias) = ty.kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return false;
        };
        self.tcx
            .explicit_item_bounds(assoc)
            .iter_instantiated_copied(self.tcx, alias.args)
            .any(|clause| {
                clause
                    .skip_norm_wip()
                    .0
                    .as_trait_clause()
                    .is_some_and(|bound| self.sealed_scalar_trait(bound.skip_binder().def_id()))
            })
    }

    // Every concrete implementation of a local trait whose associated type is
    // a fixed array of real `core::mem::MaybeUninit<u8>`. The layout queries
    // rule out padding or alignment changing the byte view; type identity is
    // rustc's lang item, never a same-named local or dependency type.
    pub fn byte_assoc_capacity(
        &self,
        owner: DefId,
        assoc: DefId,
    ) -> Option<u64> {
        let tcx = self.tcx;
        // The byte-view proof must be closed over every implementation of the
        // trait. That is only justified when the trait cannot be named from a
        // downstream crate; otherwise an unknown implementation could choose a
        // non-array associated buffer after this crate was translated.
        if !tcx.generics_of(assoc).own_params.is_empty()
            || tcx.generics_of(owner).count() != 1
            || !owner.is_local()
            || tcx
                .effective_visibilities(())
                .is_exported(owner.expect_local())
        {
            return None;
        }
        let impls = self.all_trait_impls.get(&owner)?;
        if impls.is_empty() {
            return None;
        }
        let mut capacity = 0;
        for &imp in impls {
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
                return None;
            }
            let tr = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            if tr.args.len() != 1 {
                return None;
            }
            let implementor = tr.self_ty();
            if tcx.generics_of(imp).count() != 0 || implementor.has_non_region_param() {
                return None;
            }
            let target = crate::program::implemented_type(tcx, implementor, assoc)?;
            let ty::Array(element, len) = target.kind() else {
                return None;
            };
            if !maybe_uninit_u8(tcx, *element) {
                return None;
            }
            let width = array_len(tcx, *len)?;
            let env = ty::TypingEnv::fully_monomorphized();
            let element_layout = tcx.layout_of(env.as_query_input(*element)).ok()?;
            let target_layout = tcx.layout_of(env.as_query_input(target)).ok()?;
            let element_size = element_layout.size.bytes();
            if element_size != 1
                || element_layout.align.abi.bytes() != 1
                || target_layout.size.bytes() != element_size * width
                || target_layout.align.abi.bytes() != element_layout.align.abi.bytes()
            {
                return None;
            }
            capacity = capacity.max(width);
        }
        Some(capacity)
    }

    // Blood has type parameters but no value parameters. A zero-argument
    // operation keeps the constant available even to a generic constructor
    // with no inputs. Keep usize and u64 (and char and u32) distinct.
    pub fn const_param_bound(&self, id: DefId) -> Code {
        let ty = self
            .tcx
            .type_of(id)
            .instantiate_identity()
            .skip_normalization();
        self.const_trait(ty)
    }

    fn const_trait(&self, ty: Ty<'tcx>) -> Code {
        if !matches!(ty.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_)) || wide_int(ty) {
            return Err(format!("unsupported const parameter type {ty}"));
        }
        let value = self.blood(ty)?;
        let name = format!("BaConst_{ty}");
        self.witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub trait {name} {{ fn value() -> {value} }}"));
        Ok(name)
    }

    pub fn const_argument(&self, arg: ty::Const<'tcx>) -> Code {
        if let ty::ConstKind::Param(param) = arg.kind() {
            return Ok(type_param_name(param.name, param.index));
        }
        if arg.has_non_region_param() || arg.has_escaping_bound_vars() {
            return Err(format!("unresolved const argument {arg}"));
        }
        let env = ty::TypingEnv::fully_monomorphized();
        let value = self
            .tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(arg))
            .ok()
            .and_then(|arg| arg.try_to_value())
            .ok_or("unevaluated const argument")?;
        let bound = self.const_trait(value.ty)?;
        let ty = self.blood(value.ty)?;
        let bits = value
            .try_to_bits(self.tcx, env)
            .ok_or("non-scalar const argument")?;
        let literal = if value.ty.is_bool() {
            (bits != 0).to_string()
        } else if value.ty.is_signed() {
            let (width, _) = value.ty.int_size_and_signed(self.tcx);
            width.sign_extend(bits).to_string()
        } else {
            bits.to_string()
        };
        let name = format!("{bound}_{}", literal.replace('-', "neg"));
        self.witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| {
                format!(
                    "@derive(Copy)\npub struct {name} {{}}\n\
                     impl {bound} for {name} {{ fn value() -> {ty} {{ {literal} }} }}"
                )
            });
        Ok(name)
    }

    // rustc's type solver can miss a conditional Copy impl for an external
    // generic ADT even though its metadata records the impl. Accept only the
    // identity-shaped impl whose extra predicates are inert for the ADT: those
    // are exactly the conditions Blood's structural derive can represent.
    fn conditional_copy_impl(&self, def: ty::AdtDef<'tcx>) -> bool {
        let tcx = self.tcx;
        let Some(copy) = tcx.lang_items().copy_trait() else {
            return false;
        };
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let adt_env = tcx.param_env(def.did());
        let implied_by_type = |clause: ty::Clause<'tcx>| {
            let obligation = Obligation::new(
                tcx,
                ObligationCause::dummy(),
                adt_env,
                clause,
            );
            infcx.predicate_must_hold_modulo_regions(&obligation)
        };
        tcx.all_impls(copy).any(|imp| {
            let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
            let ty::Adt(imp_def, args) = self_ty.kind() else {
                return false;
            };
            if *imp_def != def || *args != ty::GenericArgs::identity_for_item(tcx, imp) {
                return false;
            }
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
                return false;
            }
            let mut copy_params = std::collections::HashSet::new();
            let adt_clauses = tcx.explicit_clauses_of(def.did()).clauses;
            let outlives_implied_by_type = |clause: &ty::Clause<'tcx>| {
                adt_clauses
                    .iter()
                    .any(|(adt_clause, _)| adt_clause.kind() == clause.kind())
            };
            for (clause, _) in tcx.explicit_clauses_of(imp).clauses {
                match clause.kind().skip_binder() {
                    ty::ClauseKind::Trait(pred) => {
                        if pred.polarity != ty::ClausePolarity::Positive {
                            return false;
                        }
                        let tr = pred.trait_ref.def_id;
                        if tr == copy
                            && matches!(pred.trait_ref.self_ty().kind(), ty::Param(param) if {
                                copy_params.insert(param.index);
                                true
                            })
                        {
                            continue;
                        }
                        // Bounds already implied by the ADT itself are inert.
                        // Region-carrying predicates must match exactly; modulo
                        // regions would erase a stricter lifetime requirement.
                        let implied = if clause.has_regions() {
                            adt_clauses.iter().any(|(adt_clause, _)| {
                                adt_clause.kind() == clause.kind()
                            })
                        } else {
                            implied_by_type(*clause)
                        };
                        if !implied {
                            return false;
                        }
                    }
                    ty::ClauseKind::ConstArgHasType(..) => (),
                    ty::ClauseKind::RegionOutlives(..) | ty::ClauseKind::TypeOutlives(..)
                        if outlives_implied_by_type(clause) =>
                    {
                        ()
                    }
                    _ => return false,
                }
            }
            tcx.generics_of(imp).own_params.iter().all(|param| {
                !matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                    || copy_params.contains(&param.index)
            })
        })
    }

    // Use only for declarations that explicitly require all type parameters
    // to be Copy, even if the source method has weaker bounds.
    pub fn is_copy_with_copy_params(&self, value: Ty<'tcx>) -> bool {
        let saved = self.typing_env.take();
        let copy = self.is_copy(value);
        self.typing_env.replace(saved);
        copy
    }

    // Outside a function body there is no real typing environment. Ask rustc
    // whether the aggregate is Copy under the legacy parameter assumptions;
    // inside a body the affine environment below takes precedence.
    pub fn is_copy(&self, value: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        // Associated types become unconstrained parameters. Unlike a type
        // parameter they do not start with a Copy bound: only a projection
        // whose Rust associated-type declaration requires Copy can be passed
        // as a Copy Blood parameter.
        let mut env = ty::TypingEnv::fully_monomorphized();
        if let Some(copy) = tcx.lang_items().copy_trait() {
            let params = value
                .walk()
                .filter_map(|arg| arg.as_type())
                .filter(|t| matches!(t.kind(), ty::Param(_)));
            let projections = value
                .walk()
                .filter_map(|arg| arg.as_type())
                .filter(|t| {
                    matches!(
                        t.kind(),
                        ty::Alias(_, alias)
                            if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if projection_copy(tcx, def_id))
                    )
                });
            let bounds = params.chain(projections).flat_map(|param| {
                [Some(copy), tcx.lang_items().sized_trait()]
                    .into_iter()
                    .flatten()
                    .map(move |id| ty::TraitRef::new(tcx, id, [param]).upcast(tcx))
            });
            // rustc needs ConstArgHasType even when asking whether an ADT
            // is Copy. The synthetic environment has no caller, so only the
            // declaration itself has a known owner for its const parameters.
            let clauses = rustc_infer::traits::util::elaborate(tcx, bounds);
            env.param_env = if self.typing_env.borrow().is_none()
                && value.has_non_region_param()
                && value
                    .walk()
                    .any(|arg| arg.as_const().is_some_and(|c| c.has_non_region_param()))
            {
                let ty::Adt(def, args) = *value.kind() else {
                    return false;
                };
                if args != ty::GenericArgs::identity_for_item(tcx, def.did()) {
                    return false;
                }
                let const_bounds =
                    tcx.param_env(def.did())
                        .caller_bounds()
                        .into_iter()
                        .filter(|clause| {
                            matches!(
                                clause.kind().skip_binder(),
                                ty::ClauseKind::ConstArgHasType(..)
                            )
                        });
                ty::ParamEnv::new(tcx, clauses.chain(const_bounds))
            } else {
                ty::ParamEnv::new(tcx, clauses)
            };
        }
        // A specialized Rust Copy impl (e.g. only Inner<i32>) cannot
        // supply Copy for the generic Blood declaration Inner<T>. Inside a
        // function body, use the real param environment instead of assuming
        // every parameter Copy: affine Rust parameters are affine in Blood.
        let copy = if let Some(current) = *self.typing_env.borrow()
            && value.has_non_region_param()
        {
            tcx.type_is_copy_modulo_regions(current, value)
        } else {
            tcx.type_is_copy_modulo_regions(env, value)
        };
        if !copy {
            return false;
        }
        let mut parts = value.walk();
        while let Some(arg) = parts.next() {
            let Some(ty) = arg.as_type() else { continue };
            // Copying a shared reference copies only the reference. In
            // Option<&Vec<T>>, for example, the vector stays borrowed.
            if ty.is_ref() {
                parts.skip_current_subtree();
                continue;
            }
            if let ty::Adt(def, args) = ty.kind()
                && (args.types().next().is_some() || args.consts().next().is_some())
            {
                let declared = tcx
                    .type_of(def.did())
                    .instantiate_identity()
                    .skip_normalization();
                // A specialized Rust impl can make Inner<i32> Copy while the
                // generic Blood declaration Inner<T> remains linear. Blood can
                // only use the conditional structural implementation, so judge
                // the declared generic shape with type parameters assumed Copy.
                if declared == ty {
                    continue;
                }
                if !self.is_copy_with_copy_params(declared) {
                    return false;
                }
            }
        }
        true
    }

    // Recursive link vectors can hold opaque pointer-sized words. Only
    // thin pointers to the same node type qualify. Bare raw pointers remain
    // unrepresentable, including the elements of any other container.
    pub fn recursive_link(&self, element: Ty<'tcx>) -> bool {
        let ty::RawPtr(node, hir::Mutability::Mut) = *element.kind() else {
            return false;
        };
        let ty::Adt(def, args) = *node.kind() else {
            return false;
        };
        let tcx = self.tcx;
        tcx.data_layout.pointer_size().bits() == 64
            && def.did().is_local()
            && def.is_struct()
            && node.is_sized(tcx, ty::TypingEnv::fully_monomorphized())
            && def.all_fields().any(|field| {
                let ty = tcx.type_of(field.did).instantiate(tcx, args).skip_normalization();
                self.vec_element(ty) == Some(element)
            })
    }

    // Blood 0.0.19 accepts Vec.with_capacity<Node<T>> during checking but
    // fails to link it when Node<T> recursively contains itself.
    pub fn recursive_generic(&self, element: Ty<'tcx>) -> bool {
        element.walk().filter_map(|a| a.as_type()).any(|ty| {
            let ty::Adt(def, args) = ty.kind() else {
                return false;
            };
            def.did().is_local()
                && !self.vector_trees.contains_key(&def.did())
                && args.types().next().is_some()
                && def.all_fields().any(|field| {
                    let field_ty = self
                        .tcx
                        .type_of(field.did)
                        .instantiate_identity()
                        .skip_normalization();
                    field_ty
                        .walk()
                        .filter_map(|a| a.as_type())
                        .any(|t| t.ty_adt_def() == Some(*def))
                })
        })
    }

    // Elements stored in a shared-slice iterator snapshot must be inert
    // immutable data. rustc's Freeze query is the authoritative interior-
    // mutability test: Cell/RefCell/atomics are not snapshot-safe even when
    // their payload is primitive. Besides primitives, admit only immutable
    // value-shaped data whose erased Blood representation is exact: text,
    // transparent shared Arc<str> text, and immutable aggregates of those.
    pub fn inert_snapshot_element(&self, ty: Ty<'tcx>) -> bool {
        self.inert_snapshot_element_at(ty, 0, &mut Vec::new())
    }

    fn inert_snapshot_element_at(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
    ) -> bool {
        if depth > 32 || visiting.contains(&ty) {
            return false;
        }
        let env = self
            .typing_env
            .borrow()
            .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
        if !ty.is_freeze(self.tcx, env) {
            return false;
        }
        visiting.push(ty);
        let result = match ty.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => true,
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.inert_snapshot_element_at(field, depth + 1, visiting)),
            ty::Array(inner, _) => self.inert_snapshot_element_at(*inner, depth + 1, visiting),
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.inert_snapshot_element_at(args.type_at(0), depth + 1, visiting)
            }
            ty::Adt(..) => self.shared_text(ty),
            _ => false,
        };
        visiting.pop();
        result
    }

    // Only slice iterators can additionally snapshot full records. Keep this
    // out of shared_handle_slice_element, which cloneable_data itself queries.
    pub fn slice_snapshot_element(&self, ty: Ty<'tcx>) -> bool {
        // A provably Copy element is frozen even when a type parameter keeps
        // the freeze query from proving it: interior mutability types are
        // never Copy in safe Rust, and the copy itself is always trivial,
        // so snapshotting one is observationally exact.
        let copy = {
            let copy_env = (*self.typing_env.borrow())
                .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
            self.tcx.type_is_copy_modulo_regions(copy_env, ty)
        };
        self.inert_snapshot_element(ty)
            || (matches!(ty.kind(), ty::Adt(def, _) if def.did().is_local())
                && (!ty.has_non_region_param() || copy)
                && (self.shared_element_freeze(ty) || copy)
                && self.snapshot_cloneable_data(ty)
                && !self.handwritten_clone_in_tree(ty, 0, &mut HashSet::new()))
    }

    // A local Clone for a wrapper can be as inert as a derive. Verify a
    // single record construction, copying or cloning each corresponding
    // field. The caller checks the entire tree for custom field effects.
    pub(crate) fn structural_clone_body(&self, method: DefId) -> bool {
        let Some(local) = method.as_local() else { return false };
        let body = self.tcx.hir_body_owned_by(local);
        let [param] = body.params else { return false };
        let hir::PatKind::Binding(_, binding, _, None) = param.pat.kind else { return false };
        let hir::ExprKind::Block(block, None) = body.value.kind else { return false };
        let Some(tail) = block.expr else { return false };
        let hir::ExprKind::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
            return false;
        };
        let check = self.tcx.typeck(local);
        let Some(record) = check.expr_ty(tail).ty_adt_def() else { return false };
        let declared = record.all_fields();
        if !block.stmts.is_empty() || !record.is_struct() || fields.len() != declared.count() {
            return false;
        }
        // Preserve evaluation order. A plain field read must also be inert
        // under Clone, since even Copy types can customize the operation.
        fields.iter().zip(record.all_fields()).all(|(field, expected)| {
            if field.ident.name != expected.name {
                return false;
            }
            let value = match field.expr.kind {
                hir::ExprKind::MethodCall(_, receiver, [], _)
                    if check.type_dependent_def_id(field.expr.hir_id) == self.tcx.lang_items().clone_fn()
                        && check.expr_ty(receiver) == check.expr_ty(field.expr) => receiver,
                hir::ExprKind::Field(..) if check.expr_ty(field.expr).is_primitive() => field.expr,
                _ => return false,
            };
            matches!(value.kind, hir::ExprKind::Field(base, name)
                if name.name == field.ident.name
                    && matches!(base.kind, hir::ExprKind::Path(ref path)
                        if check.qpath_res(path, base.hir_id) == hir::def::Res::Local(binding)))
        })
    }

    // Immutable data can leave its original scope as a deep value snapshot
    // when it has no interior mutability, mutable references or destructor
    // ownership that Blood would model differently. Non-Copy aggregates are
    // included: Blood clone copies their plain fields, and Rust shared
    // references cannot observe later writes through them.
    pub fn cloneable_data(&self, ty: Ty<'tcx>) -> bool {
        self.cloneable_data_impl(ty, 0, &mut Vec::new(), &mut false, false)
    }

    // The external-MIR machine represents io::Error structurally. Treat that
    // representation as duplicable only inside the machine, without changing
    // the ownership rules used for ordinary HIR lowering.
    pub fn machine_cloneable_data(&self, ty: Ty<'tcx>) -> bool {
        self.cloneable_data_impl(ty, 0, &mut Vec::new(), &mut false, true)
    }

    // Snapshotting a recursive shared-reference graph could copy a cyclic or
    // shared structure recursively. Owned recursion remains fine; a repeated
    // type on a path containing a shared reference does not.
    pub(crate) fn snapshot_cloneable_data(&self, ty: Ty<'tcx>) -> bool {
        let mut shared_cycle = false;
        self.cloneable_data_impl(ty, 0, &mut Vec::new(), &mut shared_cycle, false) && !shared_cycle
    }

    fn cloneable_data_impl(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
        shared_cycle: &mut bool,
        machine_io: bool,
    ) -> bool {
        if depth > 64 {
            return false;
        }
        // Owned recursion is finite in Rust even though its type recursion is
        // not. Cut a repeated type here: every variant or field on the cycle is
        // still inspected at its first occurrence, so interior mutability
        // anywhere in the recursive shape is rejected. Shared-reference cycles
        // are recorded above and rejected by snapshot_cloneable_data.
        if visiting.contains(&ty) {
            let reference_in_cycle = visiting.iter().chain(std::iter::once(&ty)).any(|part| {
                part.is_ref()
                    || part
                        .walk()
                        .filter_map(|arg| arg.as_type())
                        .any(|part| matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Not)))
            });
            if reference_in_cycle {
                *shared_cycle = true;
            }
            return true;
        }
        visiting.push(ty);
        let result = self.cloneable_data_inner(ty, depth, visiting, shared_cycle, machine_io);
        visiting.pop();
        result
    }

    fn cloneable_data_at(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
        shared_cycle: &mut bool,
    ) -> bool {
        self.cloneable_data_impl(ty, depth, visiting, shared_cycle, false)
    }

    fn cloneable_data_inner(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
        shared_cycle: &mut bool,
        machine_io: bool,
    ) -> bool {
        // Equality bounds such as `C: Deref<Target = [T]>` determine an
        // associated projection inside the caller. Use that normal form before
        // deciding whether the snapshot carries cloneable data.
        if let Some(normal) = self.normalized_alias(ty) {
            return self.cloneable_data_impl(normal, depth, visiting, shared_cycle, machine_io);
        }
        match ty.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => true,
            // A function pointer carries no captured state. Its text input is
            // borrowed at the call site, not stored inside the snapshot.
            ty::FnPtr(sig, header) => {
                let sig = sig.skip_binder();
                !header.safety().is_unsafe()
                    && !header.c_variadic()
                    && sig.output().is_primitive()
                    && sig
                        .inputs()
                        .iter()
                        .all(|t| t.is_primitive() || shared_str(*t))
            }
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.cloneable_data_impl(field, depth + 1, visiting, shared_cycle, machine_io)),
            ty::Array(inner, _) | ty::Slice(inner) => {
                self.cloneable_data_impl(*inner, depth + 1, visiting, shared_cycle, machine_io)
            }
            ty::Ref(_, inner, hir::Mutability::Not) => {
                self.cloneable_data_impl(*inner, depth + 1, visiting, shared_cycle, machine_io)
            }
            ty::Ref(..) => false,
            _ if cow_str(self.tcx, ty)
                || cow_byte_slice(self.tcx, ty)
                || nonzero_primitive(self.tcx, ty).is_some() =>
            {
                true
            }
            ty::Adt(def, _) if machine_io && is_io_error(self.tcx, def.did()) => true,
            ty::Adt(def, args) if def.is_box() && self.global_allocator(args) => {
                self.cloneable_data_impl(args.type_at(0), depth + 1, visiting, shared_cycle, machine_io)
            }
            ty::Adt(_, _) if self.shared_handle_slice(ty) => true,
            ty::Adt(_, _) if self.shared_handle_data_at(ty, depth, visiting, shared_cycle) => true,
            ty::Adt(def, args) => {
                let tcx = self.tcx;
                let id = def.did();
                if ndarray::rank(tcx, ty).is_some() {
                    return true;
                }
                if num_bigint_kind(tcx, ty).is_some() {
                    return true;
                }
                if let Some(element) = self.slice_iter_element(ty) {
                    return self.inert_snapshot_element(element);
                }
                if let Some(inner) = self.enumerate_inner(ty) {
                    return self.cloneable_data_impl(inner, depth + 1, visiting, shared_cycle, machine_io);
                }
                if def.is_phantom_data() {
                    return true;
                }
                if tcx.is_lang_item(id, crate::LangItem::Option) {
                    return self.cloneable_data_impl(
                        args.type_at(0),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    );
                }
                if tcx.is_lang_item(id, crate::LangItem::String)
                    || tcx.is_lang_item(id, crate::LangItem::FormatArguments)
                    || tcx.is_lang_item(id, crate::LangItem::PanicLocation)
                    || self.integer_range(ty)
                    || self.shared_text(ty)
                    || Some(id) == tcx.lang_items().ordering_enum()
                {
                    return true;
                }
                if tcx.is_diagnostic_item(sym::Vec, id) {
                    return self.cloneable_data_impl(
                        args.type_at(0),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    );
                }
                if self.tree_map(ty) {
                    return self.cloneable_data_impl(
                        args.type_at(0),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    ) && self.cloneable_data_impl(
                        args.type_at(1),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    );
                }
                if let Some(element) = self.tree_set_parts(ty) {
                    return self.cloneable_data_impl(element, depth + 1, visiting, shared_cycle, machine_io);
                }
                if self.hash_map(ty) {
                    return self.cloneable_data_impl(
                        args.type_at(0),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    ) && self.cloneable_data_impl(
                        args.type_at(1),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    );
                }
                if self.hash_set(ty) {
                    return self.cloneable_data_impl(
                        args.type_at(0),
                        depth + 1,
                        visiting,
                        shared_cycle,
                        machine_io,
                    );
                }
                let structural = id.is_local() || self.external_type(id).is_ok();
                let interior = tcx.is_diagnostic_item(sym::Cell, id)
                    || matches!(
                        tcx.def_path_str(id).as_str(),
                        "core::cell::UnsafeCell"
                            | "std::cell::UnsafeCell"
                            | "core::cell::RefCell"
                            | "std::cell::RefCell"
                            | "core::cell::SyncUnsafeCell"
                            | "std::cell::SyncUnsafeCell"
                    )
                    || tcx
                        .def_path_str(id)
                        .starts_with("core::sync::atomic::Atomic")
                    || tcx
                        .def_path_str(id)
                        .starts_with("std::sync::atomic::Atomic");
                structural
                    && !interior
                    && !def.is_union()
                    && !def.has_dtor(tcx)
                    && def.all_fields().all(|field| {
                        let field_ty = tcx
                            .type_of(field.did)
                            .instantiate(tcx, args)
                            .skip_normalization();
                        self.cloneable_data_impl(field_ty, depth + 1, visiting, shared_cycle, machine_io)
                    })
            }
            // Blood generic declarations constrain type parameters to Copy
            // unless the container owns them, so a parameter is cloneable in
            // exactly the same generic subset is_copy admits.
            ty::Param(_) | ty::Alias(..) => self
                .typing_env
                .borrow()
                .map(|env| tcx_type_is_copy(self.tcx, env, ty))
                .unwrap_or_else(|| self.is_copy(ty)),
            _ => false,
        }
    }

    // A shared slice is already a Blood view. Other immutable cloneable data
    // can leave its original scope as a value snapshot without changing what
    // safe Rust code can observe. Elements containing interior mutability are
    // rejected by cloneable_data.
    pub fn snapshot_ref(&self, ty: Ty<'tcx>) -> bool {
        let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() else {
            return false;
        };
        if inner.is_str() {
            return shared_str(ty);
        }
        if inner.ty_adt_def().is_some_and(|def| is_encoded_os_str(self.tcx, def.did())) {
            return true;
        }
        if let ty::Slice(element) = inner.kind() {
            return self.cloneable_data(*element);
        }
        if inner
            .ty_adt_def()
            .is_some_and(|def| self.views.contains_key(&def.did()) && !self.names.contains_key(&def.did()))
        {
            return true;
        }
        self.cloneable_data(*inner)
    }

    // Sized Rust boxes have the same unique ownership as Blood's std.Box.
    // Unsized box contents and interiors whose mutation/destruction would be
    // observable stay outside this representation.
    pub(crate) fn erased_box(&self, args: ty::GenericArgsRef<'tcx>) -> bool {
        let inner = args.type_at(0);
        inner.is_primitive()
            || inner.is_str()
            || matches!(inner.kind(), ty::Adt(d, params)
                if d.did().is_local() && params.is_empty() && !self.recursive_declaration(*d))
    }

    // A standard I/O error cannot be cloned. Its owned box can still be
    // constructed and transferred intact to a dyn Error carrier.
    pub fn movable_box(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        self.boxed_value(ty).or_else(|| {
            let ty::Adt(def, args) = *ty.kind() else { return None };
            (def.is_box() && self.global_allocator(args) && self.io_error_enum(args.type_at(0)))
                .then(|| args.type_at(0))
        })
    }

    pub fn boxed_value(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !def.is_box() || !self.global_allocator(args) || self.erased_box(args) {
            return None;
        }
        let inner = args.type_at(0);
        if matches!(
            inner.kind(),
            ty::Str | ty::Slice(_) | ty::Dynamic(..) | ty::Param(_)
        ) || !self.cloneable_data(inner)
        {
            return None;
        }
        Some(inner)
    }

    // An Option carrying one immutable snapshot has no value in its None case,
    // so the payload type does not affect the early return shape.
    fn snapshot_value(&self, ty: Ty<'tcx>, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        if self.snapshot_ref(ty) {
            return true;
        }
        let ty::Tuple(fields) = ty.kind() else {
            return false;
        };
        fields
            .iter()
            .all(|field| self.snapshot_value(field, depth + 1))
    }

    pub fn snapshot_output(&self, ty: Ty<'tcx>) -> bool {
        if self.snapshot_value(ty, 0) {
            return true;
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && args.len() == 1
            && self.snapshot_value(args.type_at(0), 0)
    }

    pub fn mutable_view_type(&self, ty: Ty<'tcx>) -> Code {
        if mutable_slice(ty) {
            return self.signature_type(ty);
        }
        if mutable_unit(ty) {
            let ty::Ref(_, inner, _) = ty.kind() else {
                return Err(format!("not a mutable unit view {ty}"));
            };
            return Ok(format!("[{}]", self.blood(*inner)?));
        }
        if let ty::Adt(def, args) = ty.kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && args.len() == 1
        {
            return Ok(format!(
                "Option<{}>",
                self.mutable_view_type(args.type_at(0))?
            ));
        }
        Err(format!("not a mutable view {ty}"))
    }

    // Mutable slices are live views in Blood, including inside Option where
    // the None case carries no payload. Other composites stay conservative.
    pub fn mutable_view_output(&self, ty: Ty<'tcx>) -> bool {
        if mutable_view(self.tcx, ty) || mutable_unit(ty) {
            return true;
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && args.len() == 1
            && mutable_view(self.tcx, args.type_at(0))
    }

    pub fn mutable_loan_payload(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Ref(_, inner, hir::Mutability::Mut) = ty.kind() else {
            return None;
        };
        if mutable_slice(ty) || mutable_unit(ty) || inner.is_ref() {
            return None;
        }
        if matches!(inner.kind(), ty::Slice(_) | ty::Str | ty::Dynamic(..)) {
            return None;
        }
        self.cloneable_data(*inner).then_some(*inner)
    }

    // A mutable reference to cloneable non-reference data can cross a function
    // boundary as a one-element owned vector. Generated callers mutate that
    // element and reinsert it into the unique owner before the owner becomes
    // observable again.
    pub fn mutable_loan_output(&self, ty: Ty<'tcx>) -> bool {
        if self.mutable_loan_payload(ty).is_some() {
            return true;
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && args.len() == 1
            && self.mutable_loan_payload(args.type_at(0)).is_some()
    }

    pub fn mutable_loan_type(&self, ty: Ty<'tcx>) -> Code {
        if let Some(inner) = self.mutable_loan_payload(ty) {
            return Ok(format!("Vec<{}>", self.blood(inner)?));
        }
        if let ty::Adt(def, args) = ty.kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && args.len() == 1
            && let Some(inner) = self.mutable_loan_payload(args.type_at(0))
        {
            return Ok(format!("Option<Vec<{}>>", self.blood(inner)?));
        }
        Err(format!("not a mutable loan {ty}"))
    }

    // Static string literals can outlive any caller. Other references,
    // including ones hidden in Option or tuples, need a lifetime contract.
    // A Result error type cannot ride the fail channel when it mentions type
    // parameters or real borrows. Text references are exempt: Blood stores
    // them as owned copies either way, so the channel payload is exact.
    pub fn error_needs_value(&self, ty: Ty<'tcx>) -> bool {
        ty.has_non_region_param()
            || ty.has_aliases()
            || ty
                .walk()
                .filter_map(|arg| arg.as_type())
                .any(|t| matches!(*t.kind(), ty::Ref(..)) && !shared_str(t))
    }

    pub fn format_arguments(&self, ty: Ty<'tcx>) -> bool {
        matches!(
            ty.kind(),
            ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::FormatArguments)
        )
    }

    pub fn panic_location(&self, ty: Ty<'tcx>) -> bool {
        matches!(
            ty.kind(),
            ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::PanicLocation)
        )
    }

    pub fn borrowed(&self, ty: Ty<'tcx>) -> bool {
        if self.format_arguments(ty) || self.panic_location(ty) {
            return false;
        }
        ty.walk().filter_map(|arg| arg.as_type()).any(|t| {
            matches!(*t.kind(), ty::Ref(region, ..) if region != self.tcx.lifetimes.re_static || !shared_str(t))
        })
    }

    // Values whose only references are text, which Blood stores as owned copies.
    pub fn owned_text(&self, ty: Ty<'tcx>) -> bool {
        if self.format_arguments(ty) || self.panic_location(ty) {
            return true;
        }
        self.cloneable_data(ty)
            && ty
                .walk()
                .filter_map(|arg| arg.as_type())
                .all(|t| !t.is_ref() || shared_str(t))
    }

    pub fn in_trait<T>(&self, tr: DefId, map: impl FnOnce(&Self) -> T) -> T {
        let own = associated_types(self.tcx, tr)
            .into_iter()
            .map(|id| projection_name(self.tcx, "Self", id))
            .collect();
        let outer = self.projections.replace(own);
        let outer_types = self.projection_types.replace(Default::default());
        let nested = self.nested_projections.take();
        let mapped = map(self);
        self.nested_projections.replace(nested);
        self.projections.replace(outer);
        self.projection_types.replace(outer_types);
        mapped
    }

    pub fn name(&self, id: DefId) -> Code {
        if self.tcx.lang_items().ordering_enum() == Some(id) {
            // Constructor paths and signature types must share one declaration.
            return self.external_type(id);
        }
        self.names
            .get(&id)
            .cloned()
            .ok_or_else(|| format!("unsupported item {}", self.tcx.def_path_str(id)))
    }

    pub(crate) fn external_name(&self, id: DefId) -> String {
        let path = self.tcx.def_path_str(id);
        let mut name = String::from("Ext_");
        for c in path.chars() {
            if c.is_ascii_alphanumeric() {
                name.push(c);
            } else {
                name.push('_');
            }
        }
        name
    }

    // External type metadata is sufficient for immutable structural data.
    // Validate the declaration before accepting the type in a signature so an
    // opaque or recursive external type remains a TODO instead of breaking the
    // generated package.
    pub fn external_type(&self, id: DefId) -> Code {
        let tcx = self.tcx;
        if !id.is_local() && self.names.contains_key(&id) {
            return self.name(id);
        }
        // ErrorKind resolves to the structural kind type so every consumer
        // (fields, ctor paths, signatures) shares the one representation.
        if is_io_error_kind(tcx, id) {
            self.io_error_used.set(true);
            return Ok("BaIoErrorKind".into());
        }
        let builtin = tcx.is_lang_item(id, crate::LangItem::Option)
            || tcx.is_lang_item(id, crate::LangItem::String)
            || tcx.is_diagnostic_item(sym::Vec, id)
            || tcx.is_diagnostic_item(sym::Cell, id)
            || tcx.is_diagnostic_item(sym::BTreeMap, id)
            || tcx.adt_def(id).is_phantom_data()
            || tcx.adt_def(id).is_box();
        if builtin {
            return Err(format!("builtin type {}", tcx.def_path_str(id)));
        }
        let name = self.external_name(id);
        if self.external_definitions.borrow().contains_key(&id) {
            return Ok(name);
        }
        if self.names.values().any(|existing| *existing == name)
            || self
                .external_definitions
                .borrow()
                .keys()
                .any(|&other| self.external_name(other) == name)
        {
            return Err(format!(
                "external type name collision {name} for {}",
                tcx.def_path_str(id)
            ));
        }
        if !self.external_validating.borrow_mut().insert(id) {
            return Err(format!(
                "recursive external type {}",
                self.tcx.def_path_str(id)
            ));
        }
        let declaration = self.declaration(id);
        self.external_validating.borrow_mut().remove(&id);
        match declaration {
            Ok(declaration) => {
                self.external_definitions
                    .borrow_mut()
                    .insert(id, declaration);
                Ok(name)
            }
            Err(error) => Err(format!(
                "external type {}: {error}",
                self.tcx.def_path_str(id)
            )),
        }
    }

    pub fn referenced_declarations(&self, used: &str) -> Vec<String> {
        fn names(text: &str) -> impl Iterator<Item = &str> {
            text.split(|c: char| !c.is_alphanumeric() && c != '_')
        }
        let declarations = self.external_definitions.borrow();
        if declarations.is_empty() && self.views.is_empty() {
            return Vec::new();
        }
        let mut by_name = HashMap::new();
        for (&id, declaration) in declarations.iter() {
            by_name.insert(self.external_name(id), declaration);
        }
        for (&id, view) in &self.views {
            if id.is_local() || !view.declaration.is_empty() {
                by_name.insert(view.name.clone(), &view.declaration);
            }
        }
        let mut pending: Vec<_> = names(used).filter_map(|name| by_name.get(name)).collect();
        let mut seen = HashSet::new();
        let mut selected = Vec::new();
        while let Some(&declaration) = pending.pop() {
            if seen.insert(declaration) {
                pending.extend(names(declaration).filter_map(|name| by_name.get(name)));
                selected.push(declaration.clone());
            }
        }
        selected.sort();
        selected
    }

    // Wide values and tuple results (including overflow flags) use pairs.
    fn substitute_projection_tokens(&self, text: &str) -> String {
        let mut out = text.to_owned();
        for (from, to) in self.projection_substitutions.borrow().iter() {
            out = replace_type_token(&out, from, to);
        }
        out
    }

    pub fn signature_type(&self, ty: Ty<'tcx>) -> Code {
        if wide_int(ty) {
            return Ok("(u64, u64)".into());
        }
        if uninhabited_ty(self.tcx, ty, 0) {
            return Ok("()".into());
        }
        if let ty::Tuple(fields) = ty.kind()
            && fields.len() >= 2
            && fields.iter().any(wide_int)
        {
            let fields = fields
                .iter()
                .map(|t| self.signature_type(t))
                .collect::<Result<Vec<_>, _>>()?;
            return Ok(format!("({})", fields.join(", ")));
        }
        self.blood(ty)
    }

    // Owned representation of immutable borrowed data. Shared slices become
    // Vec values so a snapshot can leave a match arm or other local scope.
    pub fn snapshot_type(&self, ty: Ty<'tcx>) -> Code {
        let tcx = self.tcx;
        match *ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => {
                if inner.is_str() {
                    return Ok("str".into());
                }
                if let ty::Slice(element) = inner.kind() {
                    return Ok(format!("Vec<{}>", self.snapshot_type(*element)?));
                }
                self.snapshot_type(inner)
            }
            ty::Ref(..) => Err(format!("mutable reference in snapshot {ty}")),
            ty::Slice(inner) => Ok(format!("Vec<{}>", self.snapshot_type(inner)?)),
            ty::Array(inner, size) => {
                if matches!(size.kind(), ty::ConstKind::Param(_)) {
                    return Ok(format!("Vec<{}>", self.snapshot_type(inner)?));
                }
                let n = array_len(tcx, size).ok_or("unevaluated array length")?;
                Ok(format!("[{}; {n}]", self.snapshot_type(inner)?))
            }
            ty::Tuple(fields) if fields.len() != 1 => {
                let fields = fields
                    .iter()
                    .map(|t| self.snapshot_type(t))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            ty::Adt(..) if self.shared_text(ty) => Ok("str".into()),
            ty::Adt(def, args)
                if tcx.is_diagnostic_item(sym::Vec, def.did())
                    || tcx.is_lang_item(def.did(), crate::LangItem::Option) =>
            {
                Ok(format!(
                    "{}<{}>",
                    tcx.item_name(def.did()),
                    self.snapshot_type(args.type_at(0))?
                ))
            }
            ty::Adt(..) if self.hash_map(ty) || self.hash_set(ty) || self.tree_set(ty) => self.blood(ty),
            // A phantom type argument is never stored. Keep the layout marker
            // chosen by blood() for recursive declarations such as Id<Node>.
            ty::Adt(def, args) if self.needs_phantom_marker(def, args) => self.blood(ty),
            ty::Adt(def, args) if args.types().next().is_some() => {
                let id = def.did();
                if !id.is_local() {
                    return Err(format!("generic type {ty}"));
                }
                let name = self.name(id)?;
                let mut params = Vec::new();
                for arg in args.types() {
                    params.push(self.snapshot_type(arg)?);
                }
                Ok(format!("{name}<{}>", params.join(", ")))
            }
            _ => self.blood(ty),
        }
    }


    // Deep immutable input data can also sit behind a structural type whose
    // fields are not themselves type arguments (for example a reader struct
    // parameterized only by a lifetime). Return whether a shared borrow was
    // found; invalid data produces None rather than a negative answer so the
    // caller can distinguish "owned" from "not snapshot-safe". Type arguments
    // are not scanned apart from instantiated fields: PhantomData and other
    // zero-sized markers carry no input bytes. A repeated type is conservative
    // rejection rather than recursion into a cyclic shared structure.
    fn structural_snapshot_data(&self, ty: Ty<'tcx>, depth: u32, visiting: &mut Vec<Ty<'tcx>>) -> Option<bool> {
        if depth > 64 {
            return None;
        }
        if visiting.contains(&ty) {
            return None;
        }
        match ty.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_) | ty::Str => Some(false),
            ty::RawPtr(..) => None,
            ty::Ref(_, inner, hir::Mutability::Not) => {
                self.snapshot_cloneable_data(*inner).then_some(true)
            }
            ty::Ref(..) => None,
            ty::Slice(inner) => self.structural_snapshot_data(*inner, depth + 1, visiting),
            ty::Array(inner, _) => self.structural_snapshot_data(*inner, depth + 1, visiting),
            ty::Tuple(fields) => {
                let mut borrowed = false;
                for field in fields.iter() {
                    borrowed |= self.structural_snapshot_data(field, depth + 1, visiting)?;
                }
                Some(borrowed)
            }
            ty::Adt(def, args) => {
                let tcx = self.tcx;
                let id = def.did();
                if def.is_phantom_data() {
                    return Some(false);
                }
                if tcx.is_lang_item(id, crate::LangItem::String) {
                    return Some(false);
                }
                if tcx.is_diagnostic_item(sym::Vec, id) || tcx.is_lang_item(id, crate::LangItem::Option) {
                    return self.structural_snapshot_data(args.type_at(0), depth + 1, visiting);
                }
                if def.is_box() && self.global_allocator(args) {
                    return self.structural_snapshot_data(args.type_at(0), depth + 1, visiting);
                }
                let interior = tcx.is_diagnostic_item(sym::Cell, id)
                    || matches!(
                        tcx.def_path_str(id).as_str(),
                        "core::cell::UnsafeCell"
                            | "std::cell::UnsafeCell"
                            | "core::cell::RefCell"
                            | "std::cell::RefCell"
                            | "core::cell::SyncUnsafeCell"
                            | "std::cell::SyncUnsafeCell"
                    )
                    || tcx.def_path_str(id).starts_with("core::sync::atomic::Atomic")
                    || tcx.def_path_str(id).starts_with("std::sync::atomic::Atomic");
                let structural = id.is_local() || self.external_type(id).is_ok();
                if !structural || interior || def.is_union() || def.has_dtor(tcx) {
                    return None;
                }
                visiting.push(ty);
                let mut borrowed = false;
                for field in def.all_fields() {
                    let field_ty = tcx
                        .type_of(field.did)
                        .instantiate(tcx, args)
                        .skip_normalization();
                    borrowed |= self.structural_snapshot_data(field_ty, depth + 1, visiting)?;
                }
                visiting.pop();
                Some(borrowed)
            }
            _ if ty.is_primitive() => Some(false),
            _ => None,
        }
    }

    // A computed receiver can be stabilized before dispatching Clone
    // only if its snapshot contains no references or identity-bearing handles.
    pub(crate) fn owned_snapshot_data(&self, ty: Ty<'tcx>) -> bool {
        self.snapshot_cloneable_data(ty)
            && self.structural_snapshot_data(ty, 0, &mut Vec::new()) == Some(false)
    }

    // Immutable borrowed data can be copied at an input boundary regardless
    // of whether it is static: unlike an output snapshot, the copy does not
    // need a caller lifetime to outlive.
    pub fn snapshot_borrowed_data(&self, ty: Ty<'tcx>) -> bool {
        // A generic declaration has no caller environment in which to
        // resolve associated types or a concrete Clone implementation.
        if !ty.is_ref()
            && !ty.has_non_region_param()
            && ty.walk().any(|part| part.as_region().is_some())
            && self.structural_snapshot_data(ty, 0, &mut Vec::new()) == Some(true)
        {
            return !self.handwritten_clone_data(ty);
        }
        let mut borrowed = false;
        for part in ty.walk().filter_map(|arg| arg.as_type()) {
            let ty::Ref(_, inner, hir::Mutability::Not) = part.kind() else {
                if matches!(part.kind(), ty::Ref(..)) {
                    return false;
                }
                continue;
            };
            borrowed = true;
            if inner.is_str() {
                continue;
            }
            let cloneable = if let ty::Slice(element) = inner.kind() {
                self.snapshot_cloneable_data(*element)
            } else {
                self.snapshot_cloneable_data(*inner)
            };
            if !cloneable {
                return false;
            }
        }
        borrowed
    }

    // Composite immutable data can be returned as a deep snapshot when every
    // shared referent is plain cloneable data. Mutable references and interior
    // mutability remain escaping borrows.
    pub fn snapshot_borrowed_output(&self, ty: Ty<'tcx>) -> bool {
        if !self.shared_borrowed_output(ty) {
            return false;
        }
        self.snapshot_borrowed_data(ty)
    }

    // A static-only borrow cannot be a view of caller-owned input in the
    // erased signature. Its immutable data has to cross the boundary as an
    // owned snapshot; non-static borrows can remain Blood views.
    pub fn static_borrowed_output(&self, ty: Ty<'tcx>) -> bool {
        self.shared_borrowed_output(ty)
            && !ty.walk().any(|arg| {
                arg.as_region()
                    .is_some_and(|region| region != self.tcx.lifetimes.re_static)
                    || arg.as_type().is_some_and(|part| {
                        matches!(part.kind(), ty::Ref(region, ..) if *region != self.tcx.lifetimes.re_static)
                    })
            })
    }

    // Returned borrowed data is snapshot-safe only when no mutable reference
    // or interior mutability can be observed through it.
    pub fn shared_borrowed_output(&self, ty: Ty<'tcx>) -> bool {
        let mut borrowed = false;
        for arg in ty.walk() {
            if let Some(region) = arg.as_region()
                && region != self.tcx.lifetimes.re_static
            {
                borrowed = true;
            }
            let Some(ty) = arg.as_type() else {
                continue;
            };
            match ty.kind() {
                ty::Ref(_, _, hir::Mutability::Mut) => return false,
                ty::Ref(_, _, hir::Mutability::Not) => borrowed = true,
                ty::Adt(def, _) if tcx_is_cell(self.tcx, def.did()) => {
                    return false;
                }
                _ => (),
            }
        }
        borrowed
    }

    fn normalized_alias(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        if !matches!(ty.kind(), ty::Alias(..)) {
            return None;
        }
        // Vec and array IntoIter implement Iterator with Item exactly equal to
        // its element parameter. Typeck can leave that projection rigid in a
        // generic body even though the impl is structural.
        if let ty::Alias(_, alias) = ty.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && self
                .tcx
                .is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)
            && let Some(item) = self.contiguous_into_iter_item(alias.args.type_at(0))
                .or_else(|| self.vec_drain_item(alias.args.type_at(0)))
        {
            return Some(item);
        }
        let env = (*self.typing_env.borrow()).or_else(|| {
            (!ty.has_non_region_param()).then(ty::TypingEnv::fully_monomorphized)
        })?;
        self.tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
            .ok()
            .filter(|&normal| normal != ty)
    }

    // A regionful iterator over immutable, cloneable data can be represented
    // as the remaining immutable sequence. This is not available to borrowed
    // data types in general: their lifetime may come from a mutable lender.
    pub fn immutable_iterator_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let item = tcx.get_diagnostic_item(sym::IteratorItem)?;
        let projected = Ty::new_projection(tcx, ty::IsRigid::No, item, [ty]);
        let env = (*self.norm_env.borrow())
            .or(*self.typing_env.borrow())
            .or_else(|| (!ty.has_non_region_param()).then(ty::TypingEnv::fully_monomorphized))?;
        let item = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(projected))
            .ok()?;
        (self.cloneable_data(item) && !item.walk().any(|part| {
            part.as_type().is_some_and(|part| {
                matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Mut))
            })
        }))
        .then_some(item)
    }

    // An exclusive tree cursor lends the rows of its map. It keeps the whole
    // view and moves two bounds, since Blood cannot narrow a stored view.
    pub fn row_cursor(&self, ty: Ty<'tcx>) -> Option<[Ty<'tcx>; 2]> {
        let ty::Adt(def, args) = ty.kind() else { return None };
        let path = self.tcx.def_path_str(def.did());
        (self.tcx.crate_name(def.did().krate).as_str() == "alloc"
            && ["IterMut", "ValuesMut"].iter().any(|name| {
                path.ends_with(&format!("collections::btree_map::{name}"))
                    || path.ends_with(&format!("collections::btree::map::{name}"))
            }))
        .then(|| {
            let mut parts = args.types();
            Some([parts.next()?, parts.next()?])
        })
        .flatten()
    }

    pub fn shared_table_cursor(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, _) = ty.kind() else {
            return false;
        };
        matches!(
            (self.tcx.crate_name(def.did().krate).as_str(), self.tcx.def_path_str(def.did()).as_str()),
            ("alloc", "std::collections::btree_map::Iter"
                | "std::collections::btree_map::Keys"
                | "std::collections::btree_map::Values")
            | ("std", "std::collections::hash_map::Iter"
                | "std::collections::hash_map::Keys"
                | "std::collections::hash_map::Values"
                | "std::collections::hash_set::Iter")
        )
    }

    // An existing cursor supplies its remaining sequence in Rust iteration
    // order, including any randomized hash table order. This does not prove
    // an order for constructing a cursor from a Blood Map or Set.
    // The vector representation consumes elements as `next` or
    // `next_back` yields them, so no copying out of a generic view is needed.
    // Mutable iterators are excluded: yielding `&mut` elements would be a
    // stored loan rather than ownership of the remaining sequence.
    pub fn sequence_cursor_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty = self.normalized_alias(ty).unwrap_or(ty);
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        if def.did().is_local() || !matches!(tcx.crate_name(def.did().krate).as_str(), "alloc" | "std") {
            return None;
        }
        let path = tcx.def_path_str(def.did());
        let shared = self.shared_table_cursor(ty);
        let supported = shared || ["Iter", "Keys", "Values", "IntoIter", "IntoValues"]
            .iter()
            .any(|name| {
                path.ends_with(&format!("collections::btree::map::{name}"))
                    || path.ends_with(&format!("collections::btree_map::{name}"))
            });
        if !supported {
            return None;
        }
        let arity = if path == "std::collections::hash_set::Iter" { 1 } else { 2 };
        if args.types().count() > arity && !self.global_allocator(args) {
            return None;
        }
        // An existing shared cursor already owns the snapshot. Its abstract
        // key and value need no Clone dispatch. Construction from a map is
        // checked separately in sequence_cursor_constructor.
        let parts = || args.types().take(arity);
        let generic = shared && parts().all(|part| matches!(part.kind(), ty::Param(_)));
        if !generic && !parts().all(|part| self.snapshot_cloneable_data(part)) {
            return None;
        }
        let item = tcx.get_diagnostic_item(sym::IteratorItem)?;
        // Prove the shared Item projection in the iterator definition's
        // environment even while preparing a caller signature without an env.
        let (source, env) = if generic {
            (
                tcx.type_of(def.did()).instantiate_identity().skip_normalization(),
                ty::TypingEnv::post_analysis(tcx, def.did()),
            )
        } else {
            let env = self.typing_env.borrow().unwrap_or_else(ty::TypingEnv::fully_monomorphized);
            (ty, env)
        };
        let projected = Ty::new_projection(tcx, ty::IsRigid::No, item, [source]);
        let item = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(projected))
            .ok()?;
        if generic {
            let item = ty::EarlyBinder::bind(tcx, item).instantiate(tcx, args).skip_normalization();
            let shared = |part: Ty<'tcx>| {
                matches!(part.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if parts().any(|part| *inner == part))
            };
            let valid = match item.kind() {
                ty::Tuple(fields) => fields.len() == 2 && fields.iter().all(shared),
                _ => shared(item),
            };
            return valid.then_some(item);
        }
        if item
            .walk()
            .filter_map(|arg| arg.as_type())
            .any(|part| matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
        {
            return None;
        }
        self.cloneable_data(item).then_some(item)
    }

    pub fn blood(&self, ty: Ty<'tcx>) -> Code {
        self.blood_inner(ty)
            .map(|text| self.substitute_projection_tokens(&text))
    }

    fn blood_inner(&self, ty: Ty<'tcx>) -> Code {
        let tcx = self.tcx;
        if let Some(inner) = loan_wrapper_inner(tcx, ty) {
            return self.blood(inner);
        }
        if wide_int(ty) {
            return Ok("(u64, u64)".into());
        }
        if uninhabited_ty(tcx, ty, 0) {
            return Ok("()".into());
        }
        // A stored Result is always Blood's own std.Result value, whatever
        // the error type: every producer (a value-mode callee, a channel
        // capture or a value constructor) yields that shape, so a uniform
        // representation keeps locals, fields and parameters consistent
        // across specializations. The fail-channel representation only
        // exists for concrete errors in return position and never stores.
        if let Some((value, error)) = result_parts(tcx, ty) {
            return Ok(format!(
                "std.Result<{}, {}>",
                self.blood(value)?,
                self.blood(error)?
            ));
        }
        if let Some(inner) = nonzero_primitive(tcx, ty) {
            return self.blood(inner);
        }
        if cow_str(tcx, ty) {
            self.cow_str_used.set(true);
            return Ok("BaCowStr".into());
        }
        if let Some(inner) = cow_param(tcx, ty) {
            self.cow_param_used.set(true);
            return Ok(format!("BaCow<{}>", self.blood(inner)?));
        }
        if cow_byte_slice(tcx, ty) {
            self.cow_bytes_used.set(true);
            return Ok("BaCowBytes".into());
        }
        if let Some((_, name)) = self.nested_projections.borrow().get(&ty) {
            return Ok(name.clone());
        }
        // The layout of a cursor can require a freshly reconstructed Item
        // projection. It differs from the registered type by rustc's rigid
        // alias flag only. Compare the complete DefId path and parameter.
        if !self.nested_projections.borrow().is_empty()
            && let Some((path, index)) = crate::program::NestedProjection::from_type(ty)
            && tcx.is_diagnostic_item(sym::IntoIterator, tcx.parent(path.second()))
            && let Some((_, (_, name))) = self.nested_projections.borrow().iter().find(|(term, _)|
                crate::program::NestedProjection::from_type(**term) == Some((path, index)))
        {
            return Ok(name.clone());
        }
        if let Some(slot) = self.map_slot_type(ty) {
            return slot;
        }
        if let Some([key, value]) = self.row_cursor(ty) {
            let row = format!("({}, {})", self.blood(key)?, self.blood(value)?);
            self.witness_declarations.borrow_mut().insert("BaRowCursor".into(), ROW_CURSOR.into());
            return Ok(format!("BaRowCursor<{row}>"));
        }
        if ty.ty_adt_def().is_some_and(|def| is_std_env_args(tcx, def.did())) {
            self.witness_declarations
                .borrow_mut()
                .insert("BaArgs".into(), "pub struct BaArgs { at: u64 }".into());
            return Ok("BaArgs".into());
        }
        if let Some(item) = self.sequence_cursor_item(ty) {
            let item = self.blood(item)?;
            self.helpers.borrow_mut().insert("baSeqCursor".into());
            return Ok(format!("BaSeqCursor<{item}>"));
        }
        if let Some(projected) = into_iterator_item_projection(tcx, ty) {
            return self.blood(projected);
        }

        let forwarded = reduce_std_iter_adapter_item_projection(tcx, ty);
        if forwarded != ty {
            return self.blood(forwarded);
        }
        let revealed = reveal_local_iterator(tcx, ty);
        if revealed != ty {
            return self.blood(revealed);
        }
        if let Some(normal) = self.normalized_alias(ty) {
            return self.blood(normal);
        }
        match *ty.kind() {
            ty::Bool => Ok("bool".into()),
            ty::Char => Ok("u32".into()),
            ty::Str => Ok("str".into()),
            ty::Int(_) | ty::Uint(_) | ty::Float(_) => match ty.to_string().as_str() {
                "usize" => Ok("u64".into()),
                "isize" => Ok("i64".into()),
                "u128" | "i128" | "f128" | "f16" => Err(format!("unsupported width {ty}")),
                _ => Ok(ty.to_string()),
            },
            ty::Ref(_, inner, _) => self.blood(inner),
            ty::Slice(inner) => Ok(format!("[{}]", self.blood(inner)?)),
            ty::Array(inner, size) => {
                // Blood has no const-generic array type. Owned symbolic
                // arrays use a Vec embedding whose length is witnessed by
                // the matching BaConst_usize parameter at construction or
                // function entry.
                if matches!(size.kind(), ty::ConstKind::Param(_)) {
                    return Ok(format!("Vec<{}>", self.blood(inner)?));
                }
                let n = array_len(tcx, size).ok_or("unevaluated array length")?;
                Ok(format!("[{}; {n}]", self.blood(inner)?))
            }
            ty::Tuple(fields) if fields.len() == 1 => {
                Ok(format!("BaTuple1<{}>", self.blood(fields[0])?))
            }
            ty::Tuple(fields) => {
                let fields = fields
                    .iter()
                    .map(|t| self.blood(t))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            ty::Param(p) => Ok(type_param_name(p.name, p.index)),
            // The enclosing ADT retains its generic arguments. The marker
            // itself has one possible value and carries no runtime data.
            ty::Adt(def, _) if def.is_phantom_data() => Ok("()".into()),
            // A chain iterator is its snapshot machine: an owned copy of the
            // flat payload buffer, consumed from the back in iteration order.
            ty::Adt(def, args) if self.chain_iters.contains_key(&def.did()) => {
                let iter = &self.chain_iters[&def.did()];
                // An exclusive cursor cannot be stored or copied as owned data.
                // Only its constructor and Iterator::next admit this loan.
                if iter.mode.is_mut() {
                    return Err("mutable chain cursor escape".into());
                }
                let element = iter.element.instantiate(self.tcx, args).skip_normalization();
                Ok(format!("Vec<{}>", self.blood(element)?))
            }
            ty::Adt(def, args) if def.is_box() && self.global_allocator(args) => {
                let inner = args.type_at(0);
                if let ty::Slice(element) = inner.kind() {
                    return Ok(format!("Vec<{}>", self.blood(*element)?));
                }
                if self.erased_box(args) {
                    return self.blood(inner);
                }
                if self.movable_box(ty).is_some() {
                    return Ok(format!("std.Box<{}>", self.blood(inner)?));
                }
                Err(format!("unsupported box {ty}"))
            }
            ty::Adt(def, args)
                if tcx.is_lang_item(def.did(), crate::LangItem::MaybeUninit) =>
            {
                let inner = args.type_at(0);
                // MaybeUninit is explicit initialization state everywhere.
                // Proven raw out-parameter calls fill the Some payload; a
                // premature assume_init traps rather than inventing a zero.
                if matches!(
                    inner.kind(),
                    ty::Bool | ty::Char | ty::Int(..) | ty::Uint(..) | ty::Float(..) | ty::Param(_)
                ) {
                    return Ok(format!("Option<{}>", self.blood(inner)?));
                }
                Err(format!("unsupported type {ty}"))
            }
            ty::Adt(def, args) => {
                let id = def.did();
                if tcx.is_lang_item(id, crate::LangItem::String) {
                    return Ok("str".into());
                }
                if tcx.is_lang_item(id, crate::LangItem::FormatArguments) {
                    self.fmt_arguments_used.set(true);
                    return Ok("BaFmtArguments".into());
                }
                if tcx.is_lang_item(id, crate::LangItem::PanicLocation) {
                    self.panic_location_used.set(true);
                    return Ok("BaLocation".into());
                }
                if let Some(rank) = ndarray::rank(tcx, ty) {
                    return Ok(ndarray::declare(self, rank));
                }
                if is_duration(tcx, id) || is_time_error(tcx, id) {
                    let mut declarations = self.witness_declarations.borrow_mut();
                    declarations.entry("BaDuration".into()).or_insert_with(||
                        "@derive(Copy, Eq)\npub struct BaDuration { secs: u64, nanos: u32 }".into());
                    if is_time_error(tcx, id) {
                        declarations.entry("BaDurationError".into()).or_insert_with(||
                            "pub struct BaDurationError { magnitude: BaDuration }".into());
                        return Ok("BaDurationError".into());
                    }
                    return Ok("BaDuration".into());
                }
                if tcx.is_diagnostic_item(sym::Cell, id) {
                    return self.blood(args.type_at(0));
                }
                // Use the MIR representation for HIR as well. The offset
                // counts UTF-8 bytes consumed from the owned text.
                if Some(id) == str_chars_def(tcx) {
                    return Ok("(str, u64)".into());
                }
                if let Some(element) = self.mutable_slice_iter_element(ty) {
                    // Retain the backing slice as a loan. Observers read the
                    // half-open bounds without materializing its elements.
                    return Ok(format!("([{}], (u64, u64))", self.blood(element)?));
                }
                if let Some(element) = self.sequence_iter_element(ty) {
                    // An existing cursor can expose its indices without
                    // materializing or copying any of its elements.
                    if wide_int(element)
                        || (!matches!(element.kind(), ty::Param(_))
                            && !self.slice_snapshot_element(element))
                    {
                        return Err(format!("slice iterator element {element}"));
                    }
                    let element = self.blood(element)?;
                    return Ok(format!("(Vec<{element}>, (u64, u64))"));
                }
                if self.contiguous_into_iter_item(ty).is_some()
                    || self.deque_into_iter_item(ty).is_some()
                    || self.tree_set_into_iter_item(ty).is_some()
                {
                    return Ok(format!("Vec<{}>", self.blood(args.type_at(0))?));
                }
                if let Some(item) = self.slice_peekable_element(ty) {
                    return Ok(format!("(Vec<{}>, (u64, u64))", self.blood(item)?));
                }
                if let Some(item) = self.vec_peekable_item(ty) {
                    return Ok(format!("Vec<{}>", self.blood(item)?));
                }
                if let Some(name) = &self.visit_set
                    && let Some(key) = self.visit_key(ty)
                {
                    return Ok(format!("Vec<{name}<{}>>", self.blood(key)?));
                }
                if tcx.is_diagnostic_item(sym::Vec, id) && self.recursive_link(args.type_at(0)) {
                    return Ok("Vec<u64>".into());
                }
                if tcx.is_diagnostic_item(sym::Vec, id)
                    || tcx.is_lang_item(id, crate::LangItem::Option)
                {
                    return Ok(format!(
                        "{}<{}>",
                        tcx.item_name(id),
                        self.blood(args.type_at(0))?
                    ));
                }
                // VecDeque and LinkedList are emulated on Blood's Vec. The
                // emulation is exact for every operation the driver lowers;
                // front operations cost O(n) instead of O(1).
                if tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), id)
                    || tcx.is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), id)
                {
                    return Ok(format!("Vec<{}>", self.blood(args.type_at(0))?));
                }
                if let Some(element) = self.shared_handle_slice_element(ty) {
                    return Ok(format!("Vec<{}>", self.blood(element)?));
                }
                if self.shared_handle_data(ty) {
                    let target = self.shared_handle_target(ty).expect("checked shared handle");
                    return self.blood(target);
                }
                // Shared text is immutable, so a copy is indistinguishable
                // unless the program compares addresses or counts.
                if self.shared_text(ty) {
                    return Ok("str".into());
                }
                if self.integer_range(ty) {
                    let bound = self.blood(args.type_at(0))?;
                    return Ok(format!("({bound}, {bound})"));
                }
                if self.tree_map(ty) {
                    return Ok(format!(
                        "Vec<({}, {})>",
                        self.blood(args.type_at(0))?,
                        self.blood(args.type_at(1))?
                    ));
                }
                if let Some(element) = self.tree_set_parts(ty) {
                    return Ok(format!("Vec<{}>", self.blood(element)?));
                }
                if self.default_hasher(ty) {
                    self.helpers.borrow_mut().insert("baSipNew".into());
                    return Ok("BaSip".into());
                }
                if self.std_rng(ty) {
                    self.helpers.borrow_mut().insert("baStdSeed".into());
                    return Ok("BaStdRng".into());
                }
                if let Some((_, item)) = self.rand_distribution(ty) {
                    let element = self.blood(item)?;
                    return Ok(format!("({element}, {element})"));
                }
                if self.thread_rng(ty) {
                    self.witness_declarations.borrow_mut().insert(
                        "BaRngHandle".into(),
                        "pub struct BaRngHandle {}".to_string(),
                    );
                    return Ok("BaRngHandle".into());
                }
                if self.hash_map(ty) {
                    // The storage type itself has no Eq/Hash requirement.
                    // Operations on an abstract key supply their own witnesses.
                    let key = args.type_at(0);
                    if matches!(key.kind(), ty::Param(_)) && self.recursive_generic(args.type_at(1)) {
                        return Err("recursive generic map value".into());
                    }
                    if !matches!(key.kind(), ty::Param(_)) && !self.hash_key(key) {
                        return Err("hash container key".into());
                    }
                    return Ok(format!(
                        "Map<{}, {}>",
                        self.blood(key)?,
                        self.blood(args.type_at(1))?
                    ));
                }
                if self.hash_set(ty) {
                    let key = args.type_at(0);
                    if !matches!(key.kind(), ty::Param(_)) && !self.hash_key(key) {
                        return Err("hash container key".into());
                    }
                    return Ok(format!("Set<{}>", self.blood(key)?));
                }
                if let Some(kind) = num_bigint_kind(tcx, ty) {
                    // num-bigint's BigUint/BigInt are opaque mathematical
                    // integers. Blood's arbitrary-precision BigInt is the
                    // same value domain for the operations lowered here;
                    // unsigned-only behavior is guarded at each subtraction.
                    if kind == NumBigIntKind::Int {
                        return Ok("std.bigint.BigInt".into());
                    }
                    // Keep the external BigUint type name used by earlier
                    // ports. Its layout is private in Rust, so a one-field
                    // mathematical wrapper is representationally exact while
                    // preserving existing signatures and struct declarations.
                    let name = self.external_name(id);
                    if !self.external_definitions.borrow().contains_key(&id) {
                        self.external_definitions.borrow_mut().insert(
                            id,
                            format!("pub struct {name} {{ priv raw: std.bigint.BigInt }}"),
                        );
                    }
                    return Ok(name);
                }
                // io::Error and ErrorKind get a structural representation:
                // the kind, its equality and the Display text are all a
                // program can observe, and the generated pair preserves them.
                let source = line_source(tcx, ty);
                if let Some(inner) = buffered_param(tcx, ty) {
                    let inner = self.blood(inner)?;
                    self.io_error_used.set(true);
                    self.witness_declarations.borrow_mut().insert(
                        "BaBufReader".into(),
                        "pub struct BaBufReader<R> { inner: R, held: Vec<u8>, at: u64 }".into(),
                    );
                    return Ok(format!("BaBufReader<{inner}>"));
                }
                if source.is_some() || is_std_file(tcx, ty) {
                    let (name, field) = if source == Some(LineSource::Stdin) {
                        ("BaStdinLock", "held: bool")
                    } else {
                        ("BaOpenFile", "id: u64")
                    };
                    self.witness_declarations.borrow_mut()
                        .insert(name.into(), format!("pub struct {name} {{ {field} }}"));
                    return Ok(name.into());
                }
                if let Some(name) = file_status(tcx, id) {
                    self.witness_declarations.borrow_mut().insert(
                        name.into(),
                        format!("@derive(Copy)\npub struct {name} {{ mode: u32, len: u64 }}"),
                    );
                    return Ok(name.into());
                }
                if is_any_error(tcx, id) {
                    self.any_error_used.set(true);
                    return Ok("BaAnyError".into());
                }
                if is_io_error(tcx, id) {
                    self.io_error_used.set(true);
                    return Ok("BaIoError".into());
                }
                if is_io_error_kind(tcx, id) {
                    self.io_error_used.set(true);
                    return Ok("BaIoErrorKind".into());
                }
                let name = if id.is_local() {
                    self.name(id)?
                } else {
                    self.external_type(id)?
                };
                if args.types().next().is_some() || args.consts().next().is_some() {
                    let mut params = Vec::new();
                    for arg in args {
                        if let Some(value) = arg.as_const() {
                            params.push(self.const_argument(value)?);
                            continue;
                        }
                        let Some(arg) = arg.as_type() else { continue };
                        if let ty::Ref(_, inner, hir::Mutability::Mut) = arg.kind() {
                            if let Some(principal) = dynamic(*inner)
                                && let Some(name) = self.object_names.borrow().get(&principal)
                            {
                                params.push(name.clone());
                                continue;
                            }
                            // A stored mutable loan is represented by moving the
                            // lender into the owner and restoring it with a defer.
                            // This representation exists only inside a function body;
                            // signatures cannot transfer ownership of somebody else's
                            // object across the public boundary.
                            let owner_field = id.is_local()
                                && def.is_struct()
                                && def.non_enum_variant().fields.iter().any(|field| {
                                    let field_ty = tcx
                                        .type_of(field.did)
                                        .instantiate(tcx, args)
                                        .skip_normalization();
                                    tcx.erase_and_anonymize_regions(field_ty)
                                        == tcx.erase_and_anonymize_regions(arg)
                                });
                            if !self.mutable_loan_args.get() || !owner_field {
                                return Err(format!("borrowed generic argument {arg}"));
                            }
                            params.push(self.blood(*inner)?);
                            continue;
                        }
                        if arg.walk().any(|a| a.as_type().is_some_and(|t| t.is_ref())) {
                            if self.slice_iter_element(arg).is_some() {
                                params.push(self.blood(arg)?);
                                continue;
                            }
                            if arg.is_ref()
                                && self.snapshot_borrowed_data(arg)
                                && (self.owns_params(id) || self.tree_wrapper(id))
                            {
                                params.push(self.snapshot_type(arg)?);
                                continue;
                            }
                            // Copy on the aggregate only proves that its pointers
                            // can be copied. Erasing them also copies the pointees.
                            // Never use assumed Copy bounds for that operation.
                            let current_env = *self.typing_env.borrow();
                            if !arg.is_ref()
                                && let Some(env) = current_env
                                && tcx.type_is_copy_modulo_regions(env, arg)
                                && arg.walk().filter_map(|a| a.as_type()).all(|part| {
                                    match part.kind() {
                                        ty::Ref(_, inner, hir::Mutability::Not) =>
                                            tcx.type_is_copy_modulo_regions(env, *inner),
                                        ty::Ref(..) => false,
                                        _ => true,
                                    }
                                })
                                && self.snapshot_borrowed_data(arg)
                            {
                                params.push(self.blood(arg)?);
                                continue;
                            }
                            return Err(format!("borrowed generic argument {arg}"));
                        }
                        if self.slice_iter_element(arg).is_some() {
                            params.push(self.blood(arg)?);
                            continue;
                        }
                        let regionful = arg.walk().any(|part| {
                            part.as_region()
                                .is_some_and(|region| region != tcx.lifetimes.re_static)
                        });
                        let unsized_borrow = matches!(arg.kind(), ty::Slice(_) | ty::Str);
                        if regionful
                            && self.snapshot_borrowed_data(arg)
                            && (self.owns_params(id) || self.tree_wrapper(id))
                        {
                            params.push(self.snapshot_type(arg)?);
                            continue;
                        }
                        // A view cannot escape into an enum. Materialize a vector
                        // only if every payload is a shared borrow of this slice.
                        if let ty::Slice(element) = arg.kind()
                            && id.is_local() && def.is_enum()
                            && !arg.has_non_region_param()
                            && self.inert_snapshot_element(*element)
                            && def.all_fields().all(|field| {
                                let field_ty = tcx.type_of(field.did).instantiate(tcx, args).skip_normalization();
                                matches!(field_ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == arg)
                            })
                        {
                            params.push(self.snapshot_type(arg)?);
                            continue;
                        }
                        let unsized_snapshot = arg.is_str() && self.cloneable_data(arg);
                        if (regionful || unsized_borrow)
                            && !unsized_snapshot
                            && self.immutable_iterator_item(arg).is_none()
                        {
                            return Err(format!("borrowed generic argument {arg}"));
                        }
                        let value = self.blood(arg)?;
                        if self.needs_phantom_marker(def, args) {
                            // Blood follows type arguments when checking layout.
                            // Id<Node> inside Node would therefore be recursive
                            // even though its T appears only in PhantomData.
                            let tag = format!("BaMarker_{value}");
                            self.witness_declarations
                                .borrow_mut()
                                .entry(tag.clone())
                                .or_insert_with(|| format!("@derive(Copy)\npub struct {tag} {{}}"));
                            params.push(tag);
                        } else {
                            params.push(value);
                        }
                    }
                    for projection in self.adt_projection_fields(def.did()) {
                        let mut projected = reduce_std_iter_adapter_item_projection(
                            tcx,
                            ty::EarlyBinder::bind(tcx, projection)
                                .instantiate(tcx, args)
                                .skip_normalization(),
                        );
                        if !projected.has_non_region_param() {
                            projected = tcx
                                .try_normalize_erasing_regions(
                                    ty::TypingEnv::fully_monomorphized(),
                                    ty::Unnormalized::new_wip(projected),
                                )
                                .unwrap_or(projected);
                        }
                        params.push(self.blood(projected)?);
                    }
                    return Ok(format!("{name}<{}>", params.join(", ")));
                }
                Ok(name)
            }
            ty::Dynamic(..) => {
                let principal = dynamic(ty).ok_or("auto trait object")?;
                if let Some(name) = self.object_names.borrow().get(&principal) {
                    return Ok(name.clone());
                }
                self.name(principal)
            },
            ty::Alias(..) if opaque_trait_return(tcx, ty) => Err("opaque trait method return".into()),
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && let ty::Param(owner) = alias.args.type_at(0).kind()
                    && let name = projection_name(
                        tcx,
                        projection_owner_name(owner.name, owner.index),
                        def_id,
                    ) =>
            {
                if let Some((_, substituted)) = self
                    .projection_substitutions
                    .borrow()
                    .iter()
                    .find(|(from, _)| *from == name)
                {
                    return Ok(substituted.clone());
                }
                if let Some(concrete) = self.projection_types.borrow().get(&name) {
                    return Ok(concrete.clone());
                }
                if self.projections.borrow().contains(&name) {
                    return Ok(name);
                }
                Err(format!("unsupported type {ty}"))
            }
            // Captureless closures are zero-sized values. Their behavior is
            // not part of the value: every supported call must resolve the
            // rustc closure type statically, so the runtime representation is unit.
            ty::Closure(_, args) if args.as_closure().upvar_tys().is_empty() => {
                Ok("()".into())
            }
            // Non-capturing function pointers map to blood `fn` values: shared
            // reference parameters become owned snapshot copies, which matches
            // the read-only use a non-capturing callee can make of them.
            // Mutable reference parameters are rejected: writes would go to a
            // detached copy.
            ty::FnPtr(sig_tys, _) => {
                let sig = sig_tys.skip_binder();
                let mut params = Vec::new();
                for input in sig.inputs() {
                    let inner = match input.kind() {
                        ty::Ref(_, inner, hir::Mutability::Not) => *inner,
                        ty::Ref(..) => return Err("mutable fn pointer parameter".into()),
                        _ => *input,
                    };
                    params.push(self.blood(inner)?);
                }
                let output = match sig.output().kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => self.blood(*inner)?,
                    ty::Ref(..) => return Err("fn pointer returning reference".into()),
                    ty::Tuple(fields) if fields.is_empty() => "".into(),
                    _ => self.blood(sig.output())?,
                };
                if output.is_empty() {
                    Ok(format!("fn({})", params.join(", ")))
                } else {
                    Ok(format!("fn({}) -> {output}", params.join(", ")))
                }
            }
            // Projections on concrete self types (for example the Item of a
            // slice iterator over a parametric element) normalize inside the
            // current typing environment even when the element is generic:
            // the impl fixes the associated type unconditionally.
            ty::Alias(..) => match self.normalized_alias(ty) {
                Some(normal) => self.blood(normal),
                None => Err(format!("unsupported type {ty}")),
            },
            _ => Err(format!("unsupported type {ty}")),
        }
    }

    // Follow stored fields, not arbitrary type arguments (e.g. PhantomData).
    // Stop at indirection: only by-value fields inherit the text's ownership.
    pub fn contains_static_text(&self, ty: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        match *ty.kind() {
            // The declaration retains 'static, while typeck erases regions
            // on expressions such as a parameter of type [&'static str; N].
            ty::Ref(region, ..) => {
                (region == tcx.lifetimes.re_static || region == tcx.lifetimes.re_erased)
                    && shared_str(ty)
            }
            ty::Array(element, _) => self.contains_static_text(element),
            ty::Tuple(fields) => fields.iter().any(|field| self.contains_static_text(field)),
            ty::Adt(def, args)
                if def.did().is_local()
                    || tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    || tcx.is_diagnostic_item(sym::Result, def.did()) =>
            {
                def.all_fields().any(|field| {
                    let field_ty = tcx
                        .type_of(field.did)
                        .instantiate(tcx, args)
                        .skip_normalization();
                    self.contains_static_text(field_ty)
                })
            }
            _ => false,
        }
    }

    pub fn copies_static_text(&self, ty: Ty<'tcx>) -> bool {
        !ty.is_ref()
            && (self.format_arguments(ty) || self.panic_location(ty) || self.contains_static_text(ty))
            && self.is_copy(ty)
    }

    // A local struct snapshotting Rust `&'static str` as owned Blood text
    // cannot be moved out of a match binding. Cloning it preserves ownership
    // and the exact message bytes.
    pub fn text_snapshot(&self, ty: Ty<'tcx>) -> bool {
        if self.copies_static_text(ty) {
            return true;
        }
        let ty::Adt(def, _) = ty.peel_refs().kind() else {
            return false;
        };
        def.is_struct()
            && def.all_fields().any(|field| {
                shared_str(
                    self.tcx
                        .type_of(field.did)
                        .instantiate_identity()
                        .skip_normalization(),
                )
            })
    }

    pub fn shared_handle_target(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        ((self.tcx.is_diagnostic_item(sym::Arc, def.did())
            || self.tcx.is_diagnostic_item(sym::Rc, def.did()))
            && self.global_allocator(args))
            .then(|| args.type_at(0))
    }

    pub fn shared_handle_slice_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Slice(element) = *self.shared_handle_target(ty)?.kind() else {
            return None;
        };
        // Do not recurse into cloneable_data here. A node can itself contain
        // an Arc slice of nodes, and a custom Clone could have side effects.
        let string = element.ty_adt_def().is_some_and(|def| {
            self.tcx.is_lang_item(def.did(), crate::LangItem::String)
        });
        (string || self.inert_snapshot_element(element)).then_some(element)
    }

    // A deep structural copy of immutable destructor-free data is exact, but
    // calling a handwritten Clone impl is not: it can run user code or build a
    // different value. Standard library containers are exempted because their
    // clone implementations are structural for the representable shapes; other
    // manual impls are rejected conservatively.
    pub fn handwritten_clone_data(&self, ty: Ty<'tcx>) -> bool {
        self.handwritten_clone_in_tree(ty, 0, &mut HashSet::new())
    }

    // A manual impl can also carry #[automatically_derived]. Check the
    // expansion against the macro from the crate defining the Clone trait.
    pub(crate) fn derived_clone(&self, imp: DefId, clone_fn: DefId) -> bool {
        use rustc_span::hygiene::{ExpnKind, MacroKind};
        let expansion = self.tcx.def_span(imp).ctxt().outer_expn_data();
        matches!(expansion.kind, ExpnKind::Macro(MacroKind::Derive, sym::Clone))
            && expansion.macro_def_id.is_some_and(|id| id.krate == clone_fn.krate)
    }

    fn handwritten_clone_in_tree(
        &self,
        value: Ty<'tcx>,
        depth: u32,
        seen: &mut HashSet<Ty<'tcx>>,
    ) -> bool {
        if !seen.insert(value) {
            return false;
        }
        if depth > 64 {
            return true;
        }
        match value.kind() {
            ty::Tuple(fields) => fields
                .iter()
                .any(|field| self.handwritten_clone_in_tree(field, depth + 1, seen)),
            ty::Array(inner, _) | ty::Slice(inner) => {
                self.handwritten_clone_in_tree(*inner, depth + 1, seen)
            }
            ty::Ref(_, inner, _) => self.handwritten_clone_in_tree(*inner, depth + 1, seen),
            ty::Adt(def, args) => {
                if ndarray::rank(self.tcx, value).is_some() {
                    return false;
                }
                if num_bigint_kind(self.tcx, value).is_some() {
                    // Clone for num-bigint is an effect-free deep copy of
                    // the mathematical integer. The pinned representation
                    // has no shared or interior-mutable state.
                    return false;
                }
                // The hash container checks already require the standard
                // hasher and allocator. Only keys and values enter Blood.
                if self.hash_map(value) || self.hash_set(value) {
                    let payload = if self.hash_map(value) { 2 } else { 1 };
                    return args.types().take(payload).any(|arg| {
                        self.handwritten_clone_in_tree(arg, depth + 1, seen)
                    });
                }
                // Both owners clone their platform bytes.
                if is_std_path_buf(self.tcx, def.did()) || is_encoded_os_string(self.tcx, def.did()) {
                    return false;
                }
                let library_container = def.is_box()
                    || self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    || self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    || self.tree_map(value)
                    || self.tree_set(value)
                    || self.shared_handle_target(value).is_some();
                if library_container {
                    return args
                        .types()
                        .any(|arg| self.handwritten_clone_in_tree(arg, depth + 1, seen));
                }
                if let Some(clone_fn) = self.tcx.lang_items().clone_fn() {
                    let env = self
                        .typing_env
                        .borrow()
                        .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
                    let clone_args = self.tcx.mk_args(&[value.into()]);
                    if let Ok(Some(instance)) =
                        ty::Instance::try_resolve(self.tcx, env, clone_fn, clone_args)
                        && let Some(imp) = self.tcx.impl_of_assoc(instance.def_id())
                        && !self.derived_clone(imp, clone_fn)
                    {
                        if imp.krate != clone_fn.krate
                            && !self.tcx.lang_items().string().is_some_and(|id| id.krate == imp.krate)
                            && !self.structural_clone_body(instance.def_id())
                        {
                            return true;
                        }
                    }
                }
                args.types()
                    .any(|arg| self.handwritten_clone_in_tree(arg, depth + 1, seen))
                    || def.all_fields().any(|field| {
                        let field_ty = self
                            .tcx
                            .type_of(field.did)
                            .instantiate(self.tcx, args)
                            .skip_normalization();
                        self.handwritten_clone_in_tree(field_ty, depth + 1, seen)
                    })
            }
            _ => false,
        }
    }

    // True when dropping this type runs any user-written Drop impl. Trivial
    // glue (owned standard containers, arrays, options of plain data) only
    // releases memory, which Blood does not expose as an effect. Recursive
    // types revisit themselves through those containers; the repeated type
    // adds no new destructor beyond the occurrence already being inspected.
    pub(crate) fn has_observable_drop(&self, ty: Ty<'tcx>, env: ty::TypingEnv<'tcx>) -> bool {
        self.observable_drop_seen(ty, env, &[])
    }

    fn observable_drop_seen(
        &self,
        ty: Ty<'tcx>,
        env: ty::TypingEnv<'tcx>,
        seen: &[Ty<'tcx>],
    ) -> bool {
        let tcx = self.tcx;
        if !ty.needs_drop(tcx, env) {
            return false;
        }
        if seen.contains(&ty) {
            return false;
        }
        if seen.len() > 8 {
            return true;
        }
        let mut nested_seen = seen.to_vec();
        nested_seen.push(ty);
        match ty.kind() {
            ty::Adt(def, args) => {
                // Only ordinary owned allocations have an inert release.
                // Shared handles can run callbacks or expose a count change.
                // An anyhow error only holds values whose drop was checked
                // when they were converted into it.
                if tcx.is_lang_item(def.did(), crate::LangItem::String) || is_any_error(tcx, def.did()) {
                    return false;
                }
                if def.is_box() || tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) {
                    return !self.global_allocator(args)
                        || self.observable_drop_seen(args.type_at(0), env, &nested_seen);
                }
                let standard_owned_map = matches!(tcx.crate_name(def.did().krate).as_str(), "alloc" | "std")
                    && matches!(
                        tcx.def_path_str(def.did()).as_str(),
                        "alloc::collections::BTreeMap"
                            | "alloc::collections::BTreeSet"
                            | "std::collections::BTreeMap"
                            | "std::collections::BTreeSet"
                    );
                if standard_owned_map {
                    if !self.global_allocator(args) {
                        return true;
                    }
                    let contents = args.types().count().saturating_sub(1);
                    return args
                        .types()
                        .take(contents)
                        .any(|element| self.observable_drop_seen(element, env, &nested_seen));
                }
                // A non-generic struct can have drop-bearing fields too.
                def.has_dtor(tcx) || def.all_fields().any(|field| {
                    self.observable_drop_seen(
                        field.ty(tcx, args).skip_normalization(),
                        env,
                        &nested_seen,
                    )
                })
            }
            ty::Tuple(elems) => elems
                .iter()
                .any(|elem| self.observable_drop_seen(elem, env, &nested_seen)),
            ty::Array(elem, _) | ty::Slice(elem) => {
                self.observable_drop_seen(*elem, env, &nested_seen)
            }
            _ => true,
        }
    }

    fn shared_element_freeze(&self, ty: Ty<'tcx>) -> bool {
        let env = self
            .typing_env
            .borrow()
            .unwrap_or_else(ty::TypingEnv::fully_monomorphized);
        ty.is_freeze(self.tcx, env)
    }

    // An Rc or Arc slice of immutable cloneable data has the same observable value
    // as a Blood vector when only shared reads cross the representation. The
    // strong count and allocation are not observable in the supported subset;
    // Freeze still rejects Cell/RefCell/atomics inside the element.
    pub fn shared_handle_slice(&self, ty: Ty<'tcx>) -> bool {
        self.shared_handle_slice_element(ty).is_some()
    }

    fn shared_handle_data_at(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
        shared_cycle: &mut bool,
    ) -> bool {
        let Some(target) = self.shared_handle_target(ty) else {
            return false;
        };
        // Only erase a record handle. Scalar handles can themselves be
        // the observable payload returned to a caller, e.g. Option<Arc<u32>>.
        if !target.ty_adt_def().is_some_and(|def| def.is_struct()) {
            return false;
        }
        // Erasing the shared indirection must not make a finite shared recursive
        // type into an infinite value type.
        if visiting.contains(&target) {
            return false;
        }
        self.shared_element_freeze(target)
            && self.cloneable_data_at(target, depth + 1, visiting, shared_cycle)
            && !self.handwritten_clone_in_tree(target, 0, &mut HashSet::new())
    }

    // Shared ownership of immutable destructor-free data is transparent for
    // the value operations this representation admits. Identity and strong
    // counts remain unsupported, so deep cloning cannot be observed.
    pub fn shared_handle_data(&self, ty: Ty<'tcx>) -> bool {
        self.shared_handle_data_at(ty, 0, &mut Vec::new(), &mut false)
    }

    pub fn shared_text(&self, ty: Ty<'tcx>) -> bool {
        self.shared_handle_target(ty).is_some_and(|target| target.is_str())
    }

    // Only the standard allocator, RandomState and plain, injectively
    // represented integer keys may cross an ordered visit boundary.
    pub(crate) fn visit_key(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(_, args) = *ty.kind() else { return None };
        let set = self.vec_element(ty)?;
        let ty::Adt(_, item) = *set.kind() else { return None };
        if !self.global_allocator(args) || !self.hash_set(set) {
            return None;
        }
        let key = item.type_at(0);
        (key.is_integral() && !wide_int(key)).then_some(key)
    }

    pub fn vec_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        match ty.kind() {
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                Some(args.type_at(0))
            }
            _ => None,
        }
    }

    pub fn mutable_slice_iter_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if self.tcx.crate_name(def.did().krate).as_str() == "core"
            && matches!(self.tcx.def_path_str(def.did()).as_str(), "std::slice::IterMut" | "core::slice::IterMut")
        {
            args.types().next()
        } else {
            None
        }
    }

    // A shared, exact double-ended sequence cursor is a snapshot in iteration
    // order plus a half-open interval. For a heap this is the backing array
    // order, and for a deque it spans both runs in logical order. Slice-only
    // APIs such as as_slice must still require the actual core iterator.
    pub fn sequence_iter_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        self.slice_iter_element(ty).or_else(|| self.collection_iter_element(ty))
    }

    pub fn collection_iter_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if self.tcx.crate_name(def.did().krate).as_str() == "alloc"
            && matches!(
                self.tcx.def_path_str(def.did()).as_str(),
                "std::collections::linked_list::Iter"
                    | "std::collections::vec_deque::Iter"
                    | "std::collections::binary_heap::Iter"
                    | "std::collections::btree_set::Iter"
            )
        {
            return args.types().next();
        }
        None
    }

    pub fn slice_iter_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        let path = self.tcx.def_path_str(def.did());
        if self.tcx.crate_name(def.did().krate).as_str() == "core"
            && matches!(path.as_str(), "std::slice::Iter" | "core::slice::Iter")
        {
            args.types().next()
        } else {
            None
        }
    }

    // Keep the standard adapter's structural representation. MIR for
    // other iterators (e.g. str::Bytes) can project its inner field.
    pub fn copied_slice_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if self.tcx.crate_name(def.did().krate).as_str() != "core"
            || !matches!(
                self.tcx.def_path_str(def.did()).as_str(),
                "std::iter::Copied" | "core::iter::Copied"
            )
        {
            return None;
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        if field.name.as_str() != "it" || field.ty(self.tcx, args).skip_normalization() != args.type_at(0) {
            return None;
        }
        let element = self.slice_iter_element(args.type_at(0))?;
        (!element.has_non_region_param() && self.is_copy(element)).then_some(element)
    }

    // The standard Enumerate adapter exposes the inner iterator as its first
    // type argument. Pairing it with the slice snapshot above is a concrete
    // state representation, not a structurally guessed user type.
    pub fn enumerate_inner(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        enumerate_cursor_inner(self.tcx, ty)
    }

    pub fn enumerate_slice_iter_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        self.enumerate_inner(ty)
            .and_then(|inner| self.slice_iter_element(inner))
    }

    // `<[T]>::iter` is the only constructor of the standard shared slice
    // iterator snapshot. A user or std method merely returning the same type
    // is not enough: the receiver impl itself must be the inherent slice impl.
    pub fn standard_slice_iter_constructor(
        &self,
        id: rustc_span::def_id::DefId,
        dest_ty: Ty<'tcx>,
    ) -> bool {
        if !matches!(
            self.tcx.crate_name(id.krate).as_str(),
            "alloc" | "core" | "std"
        ) || self.tcx.item_name(id).as_str() != "iter"
            || self.tcx.trait_of_assoc(id).is_some()
            || self.slice_iter_element(dest_ty).is_none()
        {
            return false;
        }
        self.tcx
            .impl_of_assoc(id)
            .map(|impl_id| self.tcx.type_of(impl_id).skip_binder())
            .is_some_and(|self_ty| matches!(self_ty.kind(), ty::Slice(_)))
    }

    // This identifies the item type only. The object can use our bounded
    // cursor representation only if its constructor proves the iterator.
    pub fn boxed_integer_iterator(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *ty.kind() else { return None };
        if !def.is_box() || !self.global_allocator(args) {
            return None;
        }
        let inner = args.type_at(0);
        let ty::Dynamic(bounds, ..) = inner.kind() else { return None };
        let iterator = self.tcx.lang_items().iterator_trait()?;
        if dynamic(inner) != Some(iterator) {
            return None;
        }
        bounds.projection_bounds().find_map(|bound| {
            let projection = bound.skip_binder();
            let item = projection.term.as_type()?;
            (self.tcx.parent(projection.def_id) == iterator
                && self.tcx.item_name(projection.def_id).as_str() == "Item"
                && item.is_integral() && !wide_int(item)).then_some(item)
        })
    }

    pub fn integer_range(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(def, args)
            if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                && args.type_at(0).is_integral()
                && !wide_int(args.type_at(0)))
    }

    pub fn usize_range_inclusive(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(def, args)
            if self.tcx.is_lang_item(def.did(), crate::LangItem::RangeInclusiveStruct)
                && args.type_at(0) == self.tcx.types.usize)
    }

    pub fn tree_map_parts(&self, ty: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        (self.tcx.is_diagnostic_item(sym::BTreeMap, def.did()) && self.global_allocator(args))
            .then(|| (args.type_at(0), args.type_at(1)))
    }

    pub fn tree_map(&self, ty: Ty<'tcx>) -> bool {
        self.tree_map_parts(ty).is_some()
    }

    // A BTreeSet has the same value semantics as its sorted unique element
    // sequence for the value operations lowered here. The standard allocator
    // check mirrors BTreeMap; replacement allocators can have allocation or
    // deallocation effects that this representation does not model.
    pub fn tree_set_parts(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        (self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("BTreeSet"), def.did())
            && self.global_allocator(args))
            .then(|| args.type_at(0))
    }

    pub fn tree_set(&self, ty: Ty<'tcx>) -> bool {
        self.tree_set_parts(ty).is_some()
    }

    pub fn tree_set_into_iter_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        let set = self.tcx.get_diagnostic_item(rustc_span::Symbol::intern("BTreeSet"))?;
        if def.did().krate != set.krate || !self.global_allocator(args) {
            return None;
        }
        let path = self.tcx.def_path_str(def.did());
        (path.ends_with("collections::btree::set::IntoIter")
            || path.ends_with("collections::btree_set::IntoIter"))
            .then(|| args.type_at(0))
    }

    // `vec::IntoIter<T>` is represented as its backing Vec. That is exact
    // for construction and whole-collection ownership; cursor operations
    // consume the remaining Vec in place. rustc may canonicalize the facade
    // type through either std or alloc depending on the importing crate.
    pub fn vec_into_iter_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        (matches!(
            self.tcx.crate_name(def.did().krate).as_str(),
            "alloc" | "std"
        ) && matches!(
            self.tcx.def_path_str(def.did()).as_str(),
            "alloc::vec::IntoIter" | "std::vec::IntoIter"
        ) && self.global_allocator(args))
        .then(|| args.type_at(0))
    }

    // A deque cursor owns its remaining elements in logical order. Keep
    // this separate from Vec cursors, which also expose contiguous slices.
    pub fn deque_into_iter_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else { return None };
        (self.tcx.crate_name(def.did().krate).as_str() == "alloc"
            && matches!(self.tcx.def_path_str(def.did()).as_str(),
                "std::collections::vec_deque::IntoIter" | "alloc::collections::vec_deque::IntoIter")
            && self.global_allocator(args))
            .then(|| args.type_at(0))
    }

    pub fn vec_into_iter(&self, ty: Ty<'tcx>) -> bool {
        self.vec_into_iter_item(ty).is_some()
    }

    pub fn std_rng(&self, ty: Ty<'tcx>) -> bool {
        let Some(def) = ty.ty_adt_def() else { return false };
        !def.did().is_local()
            && self.tcx.def_path_str(def.did()) == "rand::prelude::StdRng"
            && rand_0_10_5_biased_configured()
            && std::env::var_os("BA_VERIFIED_RAND_CORE").is_some()
            && std::env::var_os("BA_VERIFIED_CHACHA20").is_some()
    }

    pub fn rand_distribution(&self, ty: Ty<'tcx>) -> Option<(&'static str, Ty<'tcx>)> {
        let ty::Adt(def, args) = ty.kind() else { return None };
        if def.did().is_local() || !rand_0_10_5_biased_configured() {
            return None;
        }
        let item = args.types().next()?;
        let types = &self.tcx.types;
        let krate = self.tcx.crate_name(def.did().krate);
        match self.tcx.def_path_str(def.did()).as_str() {
            "rand::distr::Uniform" | "rand_distr::Uniform" if krate.as_str() == "rand" => {
                if item == types.u32 {
                    Some(("UniformU32", item))
                } else {
                    (item == types.f64).then_some(("Uniform", item))
                }
            }
            "rand_distr::Normal" if krate.as_str() == "rand_distr"
                && std::env::var_os("BA_VERIFIED_NUM_TRAITS").is_some()
                && crate::helpers::std_gaussian().is_some() =>
            {
                if item == types.f32 {
                    Some(("NormalF32", item))
                } else {
                    (item == types.f64).then_some(("Normal", item))
                }
            }
            _ => None,
        }
    }

    // rand's thread generator handle carries no state Blood can observe:
    // every handle shares the one entropy source behind the BaRandom service.
    // Bind the canonical item while Cargo metadata independently proves the
    // sole resolved rand crate is the official 0.10.5 registry package built
    // without `unbiased`. Unknown or homonymous builds stay unsupported.
    pub fn thread_rng(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, _) = ty.kind() else {
            return false;
        };
        let id = def.did();
        self.tcx.def_path_str(id) == "rand::prelude::ThreadRng"
            && rand_0_10_5_biased_configured()
    }

    pub fn vec_drain_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if self.tcx.crate_name(def.did().krate).as_str() != "alloc"
            || !matches!(self.tcx.def_path_str(def.did()).as_str(),
                "std::vec::Drain" | "alloc::vec::Drain")
            || !self.global_allocator(args)
        {
            return None;
        }
        let item = args.types().next()?;
        (matches!(item.kind(), ty::Param(_)) || (item.is_primitive() && !wide_int(item)))
            .then_some(item)
    }

    pub fn string_drain(&self, ty: Ty<'tcx>) -> bool {
        ty.ty_adt_def().is_some_and(|def| {
            self.tcx.crate_name(def.did().krate).as_str() == "alloc"
                && matches!(self.tcx.def_path_str(def.did()).as_str(),
                    "std::string::Drain" | "alloc::string::Drain")
        })
    }

    // The initialized part of an array cursor is its remaining slice. Its
    // length can be strictly smaller than the original const capacity N.
    pub fn contiguous_into_iter_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        if let Some(item) = self.vec_into_iter_item(ty) {
            return Some(item);
        }
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if self.tcx.crate_name(def.did().krate).as_str() != "core"
            || !matches!(self.tcx.def_path_str(def.did()).as_str(),
                "std::array::IntoIter" | "core::array::IntoIter")
        {
            return None;
        }
        let item = args.type_at(0);
        (matches!(item.kind(), ty::Param(_)) || (item.is_primitive() && !wide_int(item)))
            .then_some(item)
    }

    // A shared slice has no effects on pull. Keep its half-open cursor and
    // read the front slot without advancing it for lookahead. Restrict
    // snapshots to Copy values with no embedded loans or mutable cells.
    pub fn slice_peekable_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        if !is_std_iter_peekable(self.tcx, ty) {
            return None;
        }
        let ty::Adt(_, args) = ty.kind() else { return None };
        let item = self.slice_iter_element(args.type_at(0))?;
        let scalar = |t: Ty<'tcx>| t.is_primitive() && !wide_int(t);
        let supported = scalar(item) || matches!(item.kind(), ty::Adt(def, args)
            if def.did().is_local() && def.is_struct() && self.is_copy(item)
                && def.all_fields().all(|field| {
                    let field = field.ty(self.tcx, args).skip_normalization();
                    scalar(field) || matches!(field.kind(), ty::Param(_))
                }));
        supported.then_some(item)
    }

    // Peekable<Vec::IntoIter<T>> has the same finite remaining sequence as
    // that vector cursor. Its one-item lookahead is not observable for this
    // inert source: reading the first remaining element gives the same value
    // whether or not it was already stored in the peeked slot.
    pub fn vec_peekable_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty = self.normalized_alias(ty).unwrap_or(ty);
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !matches!(self.tcx.crate_name(def.did().krate).as_str(), "core" | "std")
            || !matches!(
                self.tcx.def_path_str(def.did()).as_str(),
                "core::iter::Peekable" | "std::iter::Peekable"
            )
        {
            return None;
        }
        self.vec_into_iter_item(args.type_at(0))
    }

    fn primitive_hash_data(&self, ty: Ty<'tcx>) -> bool {
        match ty.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Str => true,
            ty::Tuple(fields) => {
                !fields.is_empty() && fields.iter().all(|field| self.primitive_hash_data(field))
            }
            ty::Adt(def, _) => {
                self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || self.shared_text(ty)
                    || self.derived_hash_key(ty)
            }
            _ => false,
        }
    }

    // Local non-generic keys have one coherent implementation. Inspect that
    // concrete impl rather than scanning every implementor in the crate graph.
    // `#[automatically_derived]` can be written manually, so also require the
    // expansion span of the builtin derive exported by the standard trait's crate.
    fn automatic_impl(&self, ty: Ty<'tcx>, tr: DefId, derive: rustc_span::Symbol) -> bool {
        let erased = self.tcx.erase_and_anonymize_regions(ty);
        self.tcx.local_trait_impls(tr).iter().any(|local| {
            let imp = local.to_def_id();
            if !self.tcx.is_automatically_derived(imp) {
                return false;
            }
            let implementation = self
                .tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization();
            if self.tcx.erase_and_anonymize_regions(implementation.self_ty()) != erased {
                return false;
            }
            if self.tcx.is_lang_item(tr, crate::LangItem::PartialEq)
                && implementation.args.type_at(1).peel_refs() != ty.peel_refs()
            {
                return false;
            }
            let expansion = self.tcx.def_span(imp).ctxt().outer_expn_data();
            matches!(
                expansion.kind,
                rustc_span::hygiene::ExpnKind::Macro(
                    rustc_span::hygiene::MacroKind::Derive,
                    name
                ) if name == derive
            ) && expansion.macro_def_id.is_some_and(|mac| mac.krate == tr.krate)
        })
    }

    // A local struct of scalar fields can use Blood's structural Eq/Hash
    // exactly when Rust's three implementations were all derived. Manual
    // implementations remain user code with potentially different semantics.
    pub fn derived_hash_key(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        let fieldless = def.is_enum() && !def.variants().is_empty() && def.all_fields().next().is_none();
        if !(def.did().is_local() && def.is_struct() || fieldless) || !args.is_empty() || def.has_dtor(self.tcx) {
            return false;
        }
        let Some(eq) = self.tcx.get_diagnostic_item(sym::Eq) else {
            return false;
        };
        let Some(hash) = self.tcx.get_diagnostic_item(sym::Hash) else {
            return false;
        };
        let Some(partial_eq) = self.tcx.lang_items().get(crate::LangItem::PartialEq) else {
            return false;
        };
        if !self.automatic_impl(ty, eq, sym::Eq)
            || !self.automatic_impl(ty, hash, sym::Hash)
            || !self.automatic_impl(ty, partial_eq, sym::PartialEq)
        {
            return false;
        }
        def.all_fields().all(|field| {
            let field_ty = self
                .tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            self.primitive_hash_data(field_ty)
        })
    }

    // Blood hashes these types with the same equality as Rust. Nominal keys
    // are admitted only for the derived structural case proved above.
    pub fn hash_key(&self, ty: Ty<'tcx>) -> bool {
        match ty.kind() {
            ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Str => true,
            ty::Ref(_, inner, hir::Mutability::Not) => self.hash_key(*inner),
            ty::Tuple(fields) => !fields.is_empty() && fields.iter().all(|f| self.hash_key(f)),
            ty::Adt(def, _) => {
                self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || self.shared_text(ty)
                    || self.derived_hash_key(ty)
            }
            _ => false,
        }
    }

    // Paths without a propagated Eq + Hash witness need a concrete key.
    pub fn concrete_hash_map(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(_, args)
            if self.hash_map(ty) && self.hash_key(args.type_at(0)))
    }

    pub fn comparable_hash_container(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(_, args)
            if (self.hash_set(ty) && self.hash_key(args.type_at(0)))
                || (self.concrete_hash_map(ty) && self.plain_equality(args.type_at(1))))
    }

    fn plain_equality(&self, ty: Ty<'tcx>) -> bool {
        match ty.kind() {
            ty::Float(_) => true,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                self.plain_equality(args.type_at(0))
            }
            _ => self.hash_key(ty),
        }
    }

    // Resolve the actual builder and associated hasher via the default
    // HashMap argument. A user-defined builder may implement the same trait.
    pub fn default_hasher(&self, candidate: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        if !matches!(candidate.kind(), ty::Adt(def, _) if !def.did().is_local()) {
            return false;
        }
        let Some(map) = tcx.get_diagnostic_item(sym::HashMap) else {
            return false;
        };
        let Some(build) = tcx.get_diagnostic_item(sym::BuildHasher) else {
            return false;
        };
        let builder = tcx.generics_of(map).param_at(2, tcx);
        let state = tcx.type_of(builder.def_id).instantiate_identity().skip_normalization();
        let items = associated_types(tcx, build);
        let [item] = items.as_slice() else {
            return false;
        };
        let projection = Ty::new_projection(tcx, ty::IsRigid::No, *item, [state]);
        self.standard_random_state(state)
            && self.normalized_alias(projection) == Some(candidate)
    }

    pub fn is_hasher_method(&self, method: DefId) -> bool {
        let tcx = self.tcx;
        let Some(owner) = tcx.trait_of_assoc(method) else {
            return false;
        };
        let Some(build) = tcx.get_diagnostic_item(sym::BuildHasher) else {
            return false;
        };
        let items = associated_types(tcx, build);
        let [item] = items.as_slice() else {
            return false;
        };
        let args = ty::GenericArgs::identity_for_item(tcx, *item);
        tcx.explicit_item_bounds(*item)
            .iter_instantiated_copied(tcx, args)
            .any(|bound| {
                bound.skip_norm_wip().0.as_trait_clause()
                    .is_some_and(|clause| clause.skip_binder().def_id() == owner)
            })
    }

    // Bind the builder by rustc identity and check the pinned field layout
    // before exposing the keys in the generated record.
    pub fn standard_random_state(&self, state: Ty<'tcx>) -> bool {
        let Some(map) = self.tcx.get_diagnostic_item(sym::HashMap) else {
            return false;
        };
        let ty::Adt(def, args) = *state.kind() else {
            return false;
        };
        let builder = self.tcx.generics_of(map).param_at(2, self.tcx);
        if !def.is_struct()
            || !args.is_empty()
            || self.tcx.type_of(builder.def_id).instantiate_identity().skip_normalization() != state
        {
            return false;
        }
        let fields = &def.non_enum_variant().fields;
        fields.len() == 2
            && fields.iter().zip(["k0", "k1"]).all(|(field, key)| {
                field.name.as_str() == key
                    && field.ty(self.tcx, args).skip_normalization() == self.tcx.types.u64
            })
    }

    pub fn hash_map(&self, ty: Ty<'tcx>) -> bool {
        self.hash_container(ty, sym::HashMap, 2)
    }

    // Record the declaration, not an instance. Even after substituting
    // RandomState the field still owns the builder alongside the entries.
    pub(crate) fn register_key_tables(&mut self, id: DefId, value: Ty<'tcx>) {
        if !id.is_local() || self.tcx.def_kind(id) != hir::def::DefKind::Struct {
            return;
        }
        let def = self.tcx.adt_def(id);
        if def.non_enum_variant().ctor.is_some() {
            return;
        }
        for field in def.all_fields() {
            let ty = self
                .tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            if let ty::Adt(map, args) = ty.kind()
                && self.tcx.is_diagnostic_item(sym::HashMap, map.did())
                && args.type_at(1) == value
                && matches!(args.type_at(2).kind(), ty::Param(_))
                && self.global_allocator(args)
            {
                self.key_tables.insert((id, field.name));
            }
        }
    }

    // A shared read can already have an ABI that omits the table and
    // builder. Keep that projection, then retry the owned declarations
    // from the innermost table up through the enclosing records.
    pub(crate) fn owned_table_declarations(
        &mut self,
        mut pending: Vec<(DefId, String)>,
    ) -> Vec<String> {
        for &(id, _) in &pending {
            self.register_key_tables(id, self.tcx.types.bool);
        }
        let mut declarations = Vec::new();
        loop {
            let count = pending.len();
            pending.retain(|(id, name)| {
                let def = self.tcx.adt_def(*id);
                if !def.all_fields().any(|field| {
                    self.key_tables.contains(&(*id, field.name))
                        || self.tcx.type_of(field.did).instantiate_identity().skip_normalization()
                            .ty_adt_def().is_some_and(|d| self.owned_table_records.contains(&d.did()))
                }) {
                    return true;
                }
                self.names.insert(*id, name.clone());
                let Ok(declaration) = self.declaration(*id) else {
                    self.names.remove(id);
                    return true;
                };
                self.owned_table_records.insert(*id);
                declarations.push(declaration);
                false
            });
            if pending.len() == count {
                return declarations;
            }
        }
    }

    pub(crate) fn key_table_field(&self, owner: Ty<'tcx>, name: rustc_span::Symbol) -> bool {
        owner
            .peel_refs()
            .ty_adt_def()
            .is_some_and(|def| self.key_tables.contains(&(def.did(), name)))
    }

    pub(crate) fn has_key_table(&self, ty: Ty<'tcx>) -> bool {
        ty.ty_adt_def().is_some_and(|def| {
            def.all_fields()
                .any(|field| self.key_tables.contains(&(def.did(), field.name)))
        })
    }

    pub fn hash_set(&self, ty: Ty<'tcx>) -> bool {
        self.hash_container(ty, sym::HashSet, 1)
    }

    fn hash_container(&self, ty: Ty<'tcx>, name: rustc_span::Symbol, payload: usize) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        self.tcx.is_diagnostic_item(name, def.did())
            && args.types().skip(payload).all(|extra| {
                extra.ty_adt_def().is_some_and(|def| {
                    let id = def.did();
                    self.tcx.is_lang_item(id, crate::LangItem::GlobalAlloc)
                        || (self.tcx.crate_name(id.krate).as_str() == "std"
                            && self.tcx.item_name(id).as_str() == "RandomState")
                })
            })
    }

    fn tree_wrapper(&self, id: DefId) -> bool {
        let def = self.tcx.adt_def(id);
        def.is_struct()
            && def.all_fields().count() == 1
            && def.all_fields().all(|f| {
                self.tree_map(
                    self.tcx
                        .type_of(f.did)
                        .instantiate_identity()
                        .skip_normalization(),
                )
            })
    }

    // An affine record can own a snapshot directly or in an optional slot.
    // Option adds no Copy requirement to its payload. Other nested generic
    // declarations may themselves require Copy.
    fn owns_params(&self, id: DefId) -> bool {
        let tcx = self.tcx;
        !tcx.generics_of(id)
            .own_params
            .iter()
            .any(|p| matches!(p.kind, ty::GenericParamDefKind::Const { .. }))
            && !self.is_copy(tcx.type_of(id).instantiate_identity().skip_normalization())
            && tcx.adt_def(id).all_fields().all(|field| {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                !ty.has_non_region_param()
                    || matches!(ty.kind(), ty::Param(_))
                    || matches!(ty.kind(), ty::Adt(def, args)
                        if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                            && matches!(args.type_at(0).kind(), ty::Param(_)))
                    || matches!(
                        ty.kind(),
                        ty::Alias(_, alias)
                            if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
                                && matches!(alias.args.type_at(0).kind(), ty::Param(_))
                    )
                    || ty.is_phantom_data()
            })
    }

    // Blood has no associated types inside aggregate declarations. A field
    // projection of an owned type parameter becomes an extra type parameter
    // of the aggregate; every use recomputes and passes the same projection.
    fn adt_projection_fields(&self, id: DefId) -> Vec<Ty<'tcx>> {
        self.adt_projection_fields_at(id, 0)
    }

    // A nested adapter such as Fuse<I> contributes I::Item to its
    // enclosing aggregate's layout even when the signature omits I::Item.
    pub(crate) fn uses_iterator_item_field(
        &self,
        ty: Ty<'tcx>,
        owner: DefId,
        index: u32,
    ) -> bool {
        let ty::Adt(def, args) = ty.peel_refs().kind() else {
            return false;
        };
        if !self.tcx.is_lang_item(owner, crate::LangItem::Iterator) {
            return false;
        }
        self.adt_projection_fields(def.did()).into_iter().any(|field| {
            let part = reduce_std_iter_adapter_item_projection(
                self.tcx,
                ty::EarlyBinder::bind(self.tcx, field)
                    .instantiate(self.tcx, args)
                    .skip_normalization(),
            );
            let ty::Alias(_, alias) = part.kind() else {
                return false;
            };
            let ty::Param(p) = alias.args.type_at(0).kind() else {
                return false;
            };
            matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                if self.tcx.parent(def_id) == owner)
                && p.index == index
        })
    }

    fn adt_projection_fields_at(&self, id: DefId, depth: u32) -> Vec<Ty<'tcx>> {
        let tcx = self.tcx;
        // Only projections on an aggregate's own type parameters can affect
        // its generic layout. Concrete field graphs can be large and cyclic.
        if !tcx.generics_of(id).own_params.iter().any(|p| {
            matches!(p.kind, ty::GenericParamDefKind::Type { .. })
        }) {
            return Vec::new();
        }
        let def = tcx.adt_def(id);
        let mut result: Vec<Ty<'tcx>> = Vec::new();
        let collect = |part: Ty<'tcx>, result: &mut Vec<Ty<'tcx>>| {
            let part = reduce_std_iter_adapter_item_projection(tcx, part);
            if opaque_trait_return(tcx, part) {
                return;
            }
            let ty::Alias(_, alias) = part.kind() else {
                return;
            };
            let ty::AliasTyKind::Projection { .. } = alias.kind else {
                return;
            };
            let ty::Param(param) = alias.args.type_at(0).kind() else {
                return;
            };
            if !tcx.generics_of(id).own_params.iter().any(|generic| {
                matches!(generic.kind, ty::GenericParamDefKind::Type { .. })
                    && generic.index == param.index
            }) {
                return;
            }
            if !result.iter().any(|existing| *existing == part) {
                result.push(part);
            }
        };
        for field in def.all_fields() {
            let ty = tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            for part in ty.walk().filter_map(|arg| arg.as_type()) {
                collect(part, &mut result);
                if depth < 8
                    && part.has_non_region_param()
                    && let ty::Adt(inner_def, args) = part.kind()
                    && inner_def.did() != id
                    && (inner_def.did().is_local() || is_std_iter_peekable(tcx, part))
                {
                    for projection in self.adt_projection_fields_at(inner_def.did(), depth + 1) {
                        let instantiated = ty::EarlyBinder::bind(tcx, projection)
                            .instantiate(tcx, args)
                            .skip_normalization();
                        collect(instantiated, &mut result);
                    }
                }
            }
        }
        result
    }

    pub(crate) fn projection_scope<'a>(&'a self, types: Vec<Ty<'tcx>>) -> impl Drop + use<'a, 'tcx> {
        struct Guard<'a, 'tcx> {
            types: &'a Types<'tcx>,
            projections: BTreeSet<String>,
        }
        impl Drop for Guard<'_, '_> {
            fn drop(&mut self) {
                self.types.projections.replace(self.projections.clone());
            }
        }
        let projections = self.projections.borrow().clone();
        {
            let mut current = self.projections.borrow_mut();
            for ty in types {
                if let ty::Alias(_, alias) = ty.kind()
                    && let ty::AliasTyKind::Projection { def_id } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                {
                    current.insert(projection_name(
                        self.tcx,
                        projection_owner_name(param.name, param.index),
                        def_id,
                    ));
                }
            }
        }
        Guard {
            types: self,
            projections,
        }
    }

    // Replacing a node allocation with table growth cannot reproduce
    // callbacks from a custom allocator linked into the translated crate.
    pub(crate) fn default_node_allocator(&self) -> bool {
        let tcx = self.tcx;
        !tcx.has_global_allocator(hir::def_id::LOCAL_CRATE)
            && !tcx.crates(()).iter().any(|&krate| tcx.has_global_allocator(krate))
    }

    pub(crate) fn global_allocator(&self, args: ty::GenericArgsRef<'tcx>) -> bool {
        args.types()
            .last()
            .and_then(|t| t.ty_adt_def())
            .is_some_and(|d| {
                !d.did().is_local()
                    && matches!(
                        self.tcx.def_path_str(d.did()).as_str(),
                        "alloc::alloc::Global" | "std::alloc::Global"
                    )
            })
    }

    // A Rust parameter can be stored as T and also tag a phantom wrapper.
    // A single Blood type argument cannot represent both. Identify the
    // parameters requiring specialization by their original binder index.
    pub(crate) fn phantom_parameters(
        &self,
        sig: ty::FnSig<'tcx>,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Result<Vec<usize>, String> {
        let mut indices = Vec::new();
        for part in sig.inputs_and_output.iter().flat_map(|ty| ty.walk()) {
            let Some(ty::Adt(wrapper, fields)) = part.as_type().map(|ty| ty.kind()) else {
                continue;
            };
            if fields.len() != 1 {
                continue;
            }
            let Some(ty::Param(param)) = fields[0].as_type().map(|t| t.kind()) else {
                continue;
            };
            let index = param.index as usize;
            let Some(&arg) = args.get(index) else { continue };
            if indices.contains(&index) || !self.needs_phantom_marker(*wrapper, self.tcx.mk_args(&[arg])) {
                continue;
            }
            let actual = arg.expect_ty();
            let env = ty::TypingEnv::fully_monomorphized();
            if !self.is_copy(actual)
                && (!actual.is_freeze(self.tcx, env)
                    || self.has_observable_drop(actual, env)
                    || !self.snapshot_cloneable_data(actual))
            {
                return Err("unverified phantom target".into());
            }
            indices.push(index);
        }
        Ok(indices)
    }

    fn needs_phantom_marker(&self, def: ty::AdtDef<'tcx>, args: ty::GenericArgsRef<'tcx>) -> bool {
        if args.len() != 1 {
            return false;
        }
        let Some(arg) = args[0].as_type() else {
            return false;
        };
        // Blood's derived Copy requires every argument to be Copy. Rust
        // wrappers can implement Copy independently of their phantom target.
        matches!(*arg.kind(), ty::Adt(target, target_args)
            if target.did().is_local()
                && target_args.is_empty()
                && self.phantom_wrapper(def)
                && (self.recursive_declaration(target)
                    || (!self.is_copy(arg)
                        && self.is_copy(Ty::new_adt(self.tcx, def, args)))))
    }

    fn phantom_wrapper(&self, def: ty::AdtDef<'tcx>) -> bool {
        if !def.did().is_local() || !def.is_struct() {
            return false;
        }
        let mut marker = false;
        for field in def.all_fields() {
            let ty = self
                .tcx
                .type_of(field.did)
                .instantiate_identity()
                .skip_normalization();
            if ty.ty_adt_def().is_some_and(|adt| adt.is_phantom_data()) {
                marker = true;
            } else if ty.has_non_region_param() {
                return false;
            }
        }
        marker
    }

    // Follow local declarations, including mutual recursion.
    fn recursive_declaration(&self, root: ty::AdtDef<'tcx>) -> bool {
        let mut seen = HashSet::new();
        let mut pending = vec![root];
        while let Some(def) = pending.pop() {
            if !seen.insert(def.did()) {
                continue;
            }
            for field in def.all_fields() {
                let ty = self
                    .tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                for child in ty.walk().filter_map(|a| a.as_type()?.ty_adt_def()) {
                    if child == root {
                        return true;
                    }
                    if child.did().is_local() {
                        pending.push(child);
                    }
                }
            }
        }
        false
    }

    // A stored error message may contain the I/O error representation,
    // immutable text, scalars and plain local records. No shared state or
    // user destructor can observe when the message is rendered.
    pub(crate) fn stored_error_data(&self, ty: Ty<'tcx>, depth: u8) -> bool {
        if depth > 12 { return false; }
        let ty::Adt(def, args) = *ty.kind() else {
            return ty.is_integral() || ty.is_bool() || ty.is_char() || ty.is_str();
        };
        let tcx = self.tcx;
        if tcx.is_lang_item(def.did(), crate::LangItem::String) || is_io_error(tcx, def.did()) {
            return true;
        }
        if def.is_box() && self.global_allocator(args) {
            return self.stored_error_data(args.type_at(0), depth + 1);
        }
        def.did().is_local() && args.is_empty() && !def.has_dtor(tcx) && !def.is_union()
            && !self.is_partial_view(ty) && def.all_fields().all(|field| {
                self.stored_error_data(field.ty(tcx, args).skip_normalization(), depth + 1)
            })
    }

    pub fn opaque_error_box(&self, ty: Ty<'tcx>) -> bool {
        matches!(*ty.kind(), ty::Adt(def, args)
            if def.is_box() && self.global_allocator(args)
                && matches!(args.type_at(0).kind(), ty::Dynamic(..))
                && dynamic(args.type_at(0)).is_some_and(|id|
                    self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("Error"), id)))
    }

    pub fn boxed_error_text(&self, ty: Ty<'tcx>) -> bool {
        shared_str(ty) || ty.ty_adt_def().is_some_and(|def| {
            self.tcx.is_lang_item(def.did(), crate::LangItem::String)
        })
    }

    // Moving a dependency error can preserve an I/O variant without
    // treating std::io::Error as cloneable. Require the complete enum. Every
    // reachable field must be owned data without a destructor of its own.
    pub(crate) fn io_error_enum(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, args) = *ty.kind() else {
            return false;
        };
        let mut io = false;
        !def.did().is_local()
            && def.is_enum()
            && args.is_empty()
            && !self.is_partial_view(ty)
            && self.owned_error_fields(ty, &mut Vec::new(), &mut io)
            && io
            && self.external_type(def.did()).is_ok()
    }

    fn owned_error_fields(&self, ty: Ty<'tcx>, open: &mut Vec<DefId>, io: &mut bool) -> bool {
        let tcx = self.tcx;
        match *ty.kind() {
            // A static literal already owns its contents for the lifetime
            // of a moved error. No caller-supplied loan can be stored here.
            ty::Ref(region, inner, hir::Mutability::Not)
                if region.is_static() && inner.is_str() => true,
            ty::Adt(def, _) if is_io_error(tcx, def.did()) => {
                *io = true;
                true
            }
            ty::Adt(def, _) if tcx.is_lang_item(def.did(), crate::LangItem::String) => true,
            ty::Adt(def, args) if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                || self.vec_element(ty).is_some() =>
            {
                self.owned_error_fields(args.type_at(0), open, io)
            }
            _ if self.opaque_error_box(ty) => true,
            ty::Adt(def, args) => {
                if def.did().is_local()
                    || def.is_union()
                    || !args.is_empty()
                    || def.has_dtor(tcx)
                    || self.is_partial_view(ty)
                    || open.contains(&def.did())
                {
                    return false;
                }
                open.push(def.did());
                let owned = def.all_fields().all(|field| {
                    self.owned_error_fields(field.ty(tcx, args).skip_normalization(), open, io)
                });
                open.pop();
                owned
            }
            ty::Array(element, _) => element.is_primitive(),
            _ => ty.is_primitive(),
        }
    }

    // Only store complete, owned values. Neither a borrowed field nor
    // a projected subset of the error is a substitute for the boxed payload.
    // The standard conversion consumes the payload, so Copy is unnecessary.
    pub fn opaque_error_payload(&self, ty: Ty<'tcx>) -> Option<String> {
        // The standard &str conversion owns the same text as From<String>.
        if self.boxed_error_text(ty) {
            return Some("str".into());
        }
        // Box<E> implements Error itself, so From boxes the box again.
        if let Some(inner) = self.movable_box(ty) {
            if self.boxed_error_text(inner) || self.movable_box(inner).is_some() {
                return None;
            }
            return Some(format!("std.Box<{}>", self.opaque_error_payload(inner)?));
        }
        let ty::Adt(def, args) = *ty.kind() else { return None };
        if !args.is_empty()
            || (self.structural_snapshot_data(ty, 0, &mut Vec::new()) != Some(false)
                && !self.io_error_enum(ty))
            || (!self.is_copy(ty) && self.handwritten_clone_data(ty))
        {
            return None;
        }
        if def.did().is_local() {
            return self.names.get(&def.did()).cloned();
        }
        // Only a structural declaration can carry the complete external
        // error. Exclude types lowered to a handle or another representation.
        let name = self.external_type(def.did()).ok()?;
        (self.blood(ty).ok()? == name).then_some(name)
    }

    pub fn register_opaque_error(&self, name: String) -> String {
        let variant = match name.strip_prefix("std.Box<").and_then(|n| n.strip_suffix('>')) {
            Some(inner) => format!("AsBox_{}", inner.trim_start_matches("r#")),
            None => format!("As{}", name.trim_start_matches("r#")),
        };
        self.opaque_error_payloads
            .borrow_mut()
            .get_or_insert_default()
            .insert(variant.clone(), name);
        variant
    }

    pub fn opaque_error_declaration(&self) -> Option<String> {
        let payloads = self.opaque_error_payloads.borrow();
        let payloads = payloads.as_ref()?;
        if payloads.is_empty() {
            return Some("pub struct BaOpaqueError { handle: u64 }".into());
        }
        let mut variants = vec!["Host { handle: u64 }".to_owned()];
        for (variant, name) in payloads {
            variants.push(format!("{variant} {{ value: {name} }}"));
        }
        Some(format!("pub enum BaOpaqueError {{ {} }}", variants.join(", ")))
    }

    pub fn opaque_error_carrier(&self) -> &'static str {
        self.opaque_error_payloads.borrow_mut().get_or_insert_default();
        "BaOpaqueError"
    }

    // A carrier may retain a caller-supplied token or a proven owned error.
    // Keep the trait object unavailable in ordinary signatures.
    fn field_type(&self, ty: Ty<'tcx>) -> Code {
        let ty::Adt(def, args) = *ty.kind() else {
            return self.blood(ty);
        };
        let tcx = self.tcx;
        if tcx.is_lang_item(def.did(), crate::LangItem::Option) {
            return Ok(format!("Option<{}>", self.field_type(args.type_at(0))?));
        }
        if self.opaque_error_box(ty) {
            return Ok(self.opaque_error_carrier().into());
        }
        self.blood(ty)
    }

    pub fn chunk_wrapper(&self, id: DefId) -> bool {
        self.mutable_chunk_sources.values().any(|source| source.wrapper == id)
    }

    // `Option<&'static [T]>` in a record holds a copy of the constant data:
    // a Blood view cannot be stored past the statement that made it.
    pub fn static_slice_field(&self, id: DefId, field: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(option, args) = *field.kind() else { return None };
        if !id.is_local() || !self.tcx.adt_def(id).is_struct()
            || !self.tcx.is_lang_item(option.did(), crate::LangItem::Option)
        {
            return None;
        }
        let ty::Ref(region, inner, hir::Mutability::Not) = *args.type_at(0).kind() else { return None };
        match *inner.kind() {
            ty::Slice(element) if region == self.tcx.lifetimes.re_static
                && (element.is_integral() || element.is_bool()) && !wide_int(element) => Some(element),
            _ => None,
        }
    }

    // A field `&'a mut W` of a larger record owns W while the record lives:
    // the exclusive loan hides W from everyone else for exactly that long.
    pub fn ceded_loan(&self, id: DefId, field: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Ref(_, inner, hir::Mutability::Mut) = *field.kind() else { return None };
        let def = tcx.adt_def(id);
        let shared = |tr: Option<DefId>| tr.is_some_and(|tr| {
            tcx.non_blanket_impls_for_ty(tr, tcx.type_of(id).instantiate_identity().skip_normalization())
                .next().is_some()
        });
        // Records of callbacks pass their fields one by one and keep the loan.
        let callbacks = tcx.param_env(id).caller_bounds().any(|clause| {
            clause.as_trait_clause()
                .is_some_and(|bound| tcx.fn_trait_kind_from_def_id(bound.def_id()).is_some())
        });
        (id.is_local()
            && matches!(inner.kind(), ty::Param(_))
            && def.is_struct()
            && def.non_enum_variant().fields.len() > 2
            && !def.has_dtor(tcx)
            && !shared(tcx.lang_items().clone_trait())
            && !callbacks)
        .then_some(inner)
    }

    // A parameter lent into the ceded field of the returned record.
    pub fn ceded_input(&self, input: Ty<'tcx>, output: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Ref(region, inner, hir::Mutability::Mut) = *input.kind() else { return None };
        let ty::Adt(def, args) = *output.kind() else { return None };
        if !self.names.contains_key(&def.did()) || !def.is_struct() { return None; }
        def.non_enum_variant().fields.iter().any(|field| {
            let raw = self.tcx.type_of(field.did).instantiate_identity().skip_normalization();
            self.ceded_loan(def.did(), raw).is_some() && {
                let ty = self.tcx.type_of(field.did).instantiate(self.tcx, args).skip_normalization();
                matches!(*ty.kind(), ty::Ref(r, t, _) if r == region && t == inner)
            }
        }).then_some(inner)
    }

    pub fn declaration(&self, id: DefId) -> Code {
        let tcx = self.tcx;
        let name = if id.is_local() {
            self.name(id)?
        } else {
            self.external_name(id)
        };
        if let Some(entry) = self.map_entry_declaration(id, &name) {
            return entry;
        }
        // Keep the backing slice fixed. Blood can borrow the returned chunk
        // after advancing the offsets without rewriting a live view.
        if is_chunks_exact(tcx, id) {
            return Ok(format!(
                "pub struct {name}<T> {{ v: [T], rem: [T], chunk_size: u64, front: u64, back: u64 }}"
            ));
        }
        if is_chunks_exact_mut(tcx, id) {
            // Count complete chunks consumed at each end. Forward-only
            // callers can keep constructing the cursor with just front.
            return Ok(format!(
                "pub struct {name}<T> {{ data: [T], width: u64, front: u64, back: u64 = 0 }}"
            ));
        }
        if let Some(impls) = self.implementations.get(&id) {
            let variants = impls
                .iter()
                .map(|&item| {
                    let ty = self.blood(
                        tcx.type_of(item)
                            .instantiate_identity()
                            .skip_normalization(),
                    )?;
                    Ok((ty.clone(), format!("As{ty} {{ value: {ty} }}")))
                })
                .collect::<Result<Vec<_>, String>>()?;
            let mut variants = variants;
            // An uninhabited implementor maps to unit and can never be the
            // receiver of a real dispatch, so its variant is dropped exactly.
            // Two implementors collapsing onto the same Blood type instead
            // make the dispatch ambiguous: the witness is a todo.
            variants.retain(|(ty, _)| ty != "()");
            let mut seen = std::collections::HashSet::new();
            if !variants.iter().all(|(ty, _)| seen.insert(ty.clone())) {
                return Err(format!("colliding witness implementors for {name}"));
            }
            let mut variants: Vec<_> = variants.into_iter().map(|(_, v)| v).collect();
            if self.global_objects.values().any(|&owner| owner == id) {
                variants.push("Host { token: u64 }".into());
            }
            if variants.is_empty() {
                // Every implementor is uninhabited, so no value of this
                // witness can ever be constructed or named by a reachable
                // body.
                return Ok(String::new());
            }
            return Ok(format!("pub enum {name} {{ {} }}", variants.join(", ")));
        }
        let def = tcx.adt_def(id);
        // PathBuf owns its platform-encoded OsString bytes. A shared Path
        // snapshot owns a copy of those same bytes, including non-UTF-8 data.
        // Keep the nominal types distinct for generic trait selection.
        if is_std_path(tcx, id) || is_std_path_buf(tcx, id)
            || is_encoded_os_str(tcx, id) || is_encoded_os_string(tcx, id)
        {
            return Ok(format!("pub struct {name} {{ encoded: Vec<u8> }}"));
        }
        if def.is_union() {
            return Err(format!("union {name}"));
        }
        if def.is_struct()
            && loan_wrapper_inner(tcx, tcx.type_of(id).instantiate_identity().skip_normalization()).is_some()
        {
            return Ok(String::new());
        }
        if def.is_enum() && def.variants().is_empty() {
            return Err(format!("empty enum {name}"));
        }
        // Implicit destructor calls are outside the source-level call graph.
        // A proved chain drain is subsumed by dropping its flat storage.
        // Values with user Drop are representable as their fields only when
        // every non-parametric field has inert release glue. Their destructor is not implicit
        // in Blood; function lowering must prove and register every observable
        // drop site explicitly. The validation lives in lower::drop_glue.
        if def.has_dtor(tcx) && !self.owned_chains.contains_key(&id) {
            if !id.is_local() {
                return Err(format!("custom Drop for {name}"));
            }
            let ty = tcx.type_of(id).instantiate_identity().skip_normalization();
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let inert_fields = if let ty::Adt(_, args) = ty.kind() {
                def.all_fields().all(|field| {
                    let field_ty = field.ty(tcx, args).skip_normalization();
                    // Bare type parameters are erased in Blood's generic
                    // storage. Concrete drops inside an instantiated owner
                    // are rejected when a drop site is lowered; non-parametric
                    // field glue has to be inert before the owner can be
                    // represented at all.
                    matches!(field_ty.kind(), ty::Param(_))
                        || !self.has_observable_drop(field_ty, env)
                })
            } else {
                false
            };
            if !inert_fields {
                return Err(format!("custom Drop for {name}"));
            }
        }
        let projection_fields = self.adt_projection_fields(id);
        let _projection_scope = self.projection_scope(projection_fields.clone());
        let mut params = Vec::new();
        for param in &tcx.generics_of(id).own_params {
            match param.kind {
                ty::GenericParamDefKind::Lifetime => (),
                ty::GenericParamDefKind::Type { .. } => {
                    params.push(type_param_name(param.name, param.index))
                }
                ty::GenericParamDefKind::Const { .. } if !id.is_local() => {
                    return Err(format!("external const generic {name}"));
                }
                ty::GenericParamDefKind::Const { .. } => {
                    self.const_param_bound(param.def_id)?;
                    params.push(type_param_name(param.name, param.index));
                }
            }
        }
        for projection in &projection_fields {
            let ty::Alias(_, alias) = projection.kind() else {
                continue;
            };
            let ty::AliasTyKind::Projection { def_id } = alias.kind else {
                continue;
            };
            let ty::Param(param) = alias.args.type_at(0).kind() else {
                continue;
            };
            let name = projection_name(tcx, projection_owner_name(param.name, param.index), def_id);
            params.push(name);
        }
        let name = if params.is_empty() {
            name
        } else {
            format!("{name}<{}>", params.join(", "))
        };
        if let Some(tree) = self.map_trees.get(&id) {
            let edges = ident(tree.edges);
            let values = ident(tree.payload);
            return Ok(format!(
                "pub struct {name} {{ {edges}: Vec<Map<{}, u64>>, {values}: Vec<Option<{}>> }}",
                params[0], params[1]
            ));
        }
        let text_snapshot = def.all_fields().any(|field| {
            shared_str(
                tcx.type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization(),
            )
        });
        let declared = tcx.type_of(id).instantiate_identity().skip_normalization();
        let parallel_loan = parallel_slice_loan(tcx, id);
        let copy = (self.is_copy(declared) || self.conditional_copy_impl(def))
            && !def.all_fields().any(|field| {
                let ty = tcx.type_of(field.did).instantiate_identity().skip_normalization();
                self.contains_static_text(tcx.erase_and_anonymize_regions(ty))
            })
            && !text_snapshot
            && !self.contains_static_text(declared);
        let mut derives = Vec::new();
        if copy {
            derives.push("Copy");
        }
        if self.derived_hash_key(declared) {
            derives.push("Eq");
            derives.push("Hash");
        }
        let derive = if derives.is_empty() {
            String::new()
        } else {
            format!("@derive({})\n", derives.join(", "))
        };
        let mut variants = Vec::new();
        for variant in def.variants() {
            let mut fields = Vec::new();
            for field in &variant.fields {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                // A Rust type can derive Copy through a shared reference even
                // when the referent cannot. If that referent becomes an owned
                // non-Copy snapshot here, the Copy contract is not
                // representable in Blood.
                if copy
                    && let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
                    && !shared_slice(ty)
                    && self.snapshot_ref(ty)
                    && !self.is_copy(*inner)
                {
                    return Err(format!("copy snapshot field {}.{}", name, field.name));
                }
                // A named field can own a snapshot of immutable text. Blood
                // cannot derive Copy on a struct containing an owned string.
                let record_view = mutable_slice(ty) && mutable_slice_record(tcx, id);
                let ceded = self.ceded_loan(id, ty);
                if !parallel_loan && !record_view && ceded.is_none() && ty
                    .walk()
                    .any(|arg| arg.as_type().is_some_and(|t| t.is_ref()))
                    && !(shared_slice(ty)
                        || (!copy && def.is_struct() && shared_str(ty))
                        || (matches!(ty.kind(), ty::Ref(..)) && self.snapshot_ref(ty))
                        || self.snapshot_borrowed_data(ty))
                {
                    return Err(format!("borrowed field {}.{}", name, field.name));
                }
                // Direct recursion through a global Vec has a finite layout.
                // All other fields must still pass the ordinary validation.
                let storage = if !id.is_local() && def.is_enum() && params.is_empty()
                    && self.vec_element(ty) == Some(declared)
                    && matches!(ty.kind(), ty::Adt(_, args) if self.global_allocator(args))
                {
                    format!("Vec<{name}>")
                } else if let Some(callback) = self.boxed_callbacks.get(&(id, field.name)) {
                    callback.name.clone()
                } else if let Some(inner) = ceded {
                    self.blood(inner)?
                } else if let Some(element) = self.static_slice_field(id, ty) {
                    format!("Option<Vec<{}>>", self.blood(element)?)
                } else if parallel_loan || record_view {
                    self.mutable_view_type(ty)?
                } else if self.key_tables.contains(&(id, field.name))
                    && let ty::Adt(_, args) = ty.kind()
                {
                    let key = self.blood(args.type_at(0))?;
                    let builder = self.blood(args.type_at(2))?;
                    let value = self.blood(args.type_at(1))?;
                    format!("(Map<{key}, {value}>, {builder})")
                } else if let Some(chain) = self.owned_chains.get(&id) {
                    format!("Vec<{}>", self.blood(chain.element)?)
                } else if let Some(tree) = self.vector_trees.get(&id)
                    && field.name == tree.children
                {
                    VectorTree::storage(&params[0])
                } else if let Some(tree) = self.binary_trees.get(&id)
                    && tree.children.contains(&field.name)
                {
                    tree.storage(&params[0])
                } else {
                    self.field_type(ty)?
                };
                // Const-parametric arrays stored as Vec lose Rust's Copy
                // contract. Do not advertise a structural copy for them.
                if copy
                    && let ty::Array(_, len) = ty.kind()
                    && matches!(len.kind(), ty::ConstKind::Param(_))
                {
                    return Err(format!("copy array stored as vector {}.{}", name, field.name));
                }
                if self.narrowed_slices.contains(&(id, field.name)) {
                    let (full, len) = crate::lower::narrowed::narrowed_names(field.name);
                    fields.push(format!("{full}: {storage}, {len}: u64"));
                    continue;
                }
                fields.push(format!("{}: {storage}", ident(field.name)));
            }
            let fields = fields.join(", ");
            if def.is_struct() {
                return Ok(format!("{derive}pub struct {name} {{ {fields} }}"));
            }
            let mut variant_name = ident(variant.name);
            if !fields.is_empty() {
                variant_name.push_str(&format!(" {{ {fields} }}"));
            }
            variants.push(variant_name);
        }
        Ok(format!(
            "{derive}pub enum {name} {{ {} }}",
            variants.join(", ")
        ))
    }
}


// A local struct that exists only to carry a single mutable borrow onward
// (serde_json's MapKey/MapKeySerializer shape). Blood has no stored loans,
// so these types are represented transparently as the referent itself:
// construction is the identity of the borrow and field access is the place.
// Only structs with exactly one field, a plain mutable reference, no Drop
// and no manual trait surface qualify; anything else keeps the diagnostic.
pub fn loan_wrapper_inner<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if !def.did().is_local() || !def.is_struct() || def.has_dtor(tcx) {
        return None;
    }
    let variant = def.non_enum_variant();
    if variant.fields.len() != 1 {
        return None;
    }
    let field = variant.fields.iter().next().unwrap();
    let field_ty = tcx.type_of(field.did).instantiate(tcx, args).skip_normalization();
    let ty::Ref(_, inner, hir::Mutability::Mut) = field_ty.kind() else {
        return None;
    };
    // The referent must be a plain value or trait object: a slice or text
    // borrow has no single owned representation to pass onward, and nested
    // references would reborrow through the wrapper in ways Blood cannot
    // write back. Dynamic trait objects are only usable after the mutable
    // witness proof; without it their type remains unsupported.
    if inner.is_ref() || inner.is_slice() || inner.is_str() {
        return None;
    }
    Some(*inner)
}

pub fn is_duration(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.crate_name(id.krate).as_str() == "core"
        && tcx.item_name(id).as_str() == "Duration"
        && matches!(tcx.def_path_str(id).as_str(), "core::time::Duration" | "std::time::Duration")
}

pub fn is_time_error(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.crate_name(id.krate).as_str() == "std"
        && tcx.item_name(id).as_str() == "SystemTimeError"
        && tcx.def_path_str(id) == "std::time::SystemTimeError"
}

pub fn is_encoded_os_str(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.item_name(id).as_str() == "OsStr"
        && tcx.def_path_str(id) == "std::ffi::OsStr"
        && tcx.sess.target.options.families.iter().any(|family| family == "unix" || family == "windows")
}

pub fn is_encoded_os_string(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.item_name(id).as_str() == "OsString"
        && tcx.def_path_str(id) == "std::ffi::OsString"
        && tcx.sess.target.options.families.iter().any(|family| family == "unix" || family == "windows")
}

pub fn is_std_path(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.item_name(id).as_str() == "Path"
        && tcx.def_path_str(id) == "std::path::Path"
}

pub fn is_std_path_buf(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.item_name(id).as_str() == "PathBuf"
        && tcx.def_path_str(id) == "std::path::PathBuf"
}

pub fn is_std_env_args(tcx: TyCtxt<'_>, id: DefId) -> bool {
    !id.is_local()
        && tcx.item_name(id).as_str() == "Args"
        && tcx.def_path_str(id) == "std::env::Args"
}

fn in_std_io(tcx: TyCtxt<'_>, id: DefId, name: &str) -> bool {
    !id.is_local()
        && matches!(tcx.crate_name(id.krate).as_str(), "std" | "core" | "alloc")
        && tcx.item_name(id).as_str() == name
        && tcx
            .def_path(id)
            .data
            .first()
            .is_some_and(|part| part.data.get_opt_name().is_some_and(|n| n.as_str() == "io"))
}

/// `std::io::Error`, never a same-named type of the program or a dependency.
#[derive(Clone, Copy, PartialEq)]
pub enum LineSource {
    Stdin,
    File,
}

impl LineSource {
    pub fn service(self) -> (&'static str, &'static str) {
        match self {
            Self::Stdin => ("BaStdinLines", "pub service BaStdinLines {\n    fn next_line() -> Option<std.Result<str, BaIoError>>;\n}"),
            Self::File => ("BaFileLines", "pub service BaFileLines {\n    fn open(path: [u8]) -> std.Result<BaOpenFile, BaIoError>;\n    fn next_line(file: BaOpenFile) -> Option<std.Result<str, BaIoError>>;\n}"),
        }
    }
}

// A `BufReader` over a reader the caller supplies.
pub fn buffered_param<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else { return None };
    (!def.did().is_local()
        && tcx.def_path_str(def.did()) == "std::io::BufReader"
        && matches!(args.type_at(0).kind(), ty::Param(_)))
    .then(|| args.type_at(0))
}

// Concrete std readers whose buffer belongs to the provider.
pub fn line_source<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<LineSource> {
    let ty::Adt(def, args) = ty.kind() else { return None };
    if tcx.is_lang_item(def.did(), crate::LangItem::String) || def.did().is_local() {
        return None;
    }
    match tcx.def_path_str(def.did()).as_str() {
        "std::io::StdinLock" => Some(LineSource::Stdin),
        "std::io::BufReader" => is_std_file(tcx, args.type_at(0)).then_some(LineSource::File),
        _ => None,
    }
}

pub fn is_std_file(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    ty.ty_adt_def().is_some_and(|def| {
        !def.did().is_local() && tcx.def_path_str(def.did()) == "std::fs::File"
    })
}

// Unix keeps the kind and the permissions of a file in one st_mode word.
pub fn file_status(tcx: TyCtxt<'_>, id: DefId) -> Option<&'static str> {
    if id.is_local()
        || tcx.crate_name(id.krate).as_str() != "std"
        || !tcx.sess.target.options.families.iter().any(|family| family == "unix")
    {
        return None;
    }
    match tcx.def_path_str(id).as_str() {
        "std::fs::Metadata" => Some("BaFileMetadata"),
        "std::fs::FileType" => Some("BaFileType"),
        "std::fs::Permissions" => Some("BaFilePermissions"),
        _ => None,
    }
}

/// `anyhow::Error` of a release whose sources were verified.
pub fn is_any_error(tcx: TyCtxt<'_>, id: DefId) -> bool {
    use std::sync::OnceLock;
    static SOURCE: OnceLock<Option<std::path::PathBuf>> = OnceLock::new();
    if id.is_local() || tcx.item_name(id).as_str() != "Error" || tcx.crate_name(id.krate).as_str() != "anyhow" {
        return false;
    }
    let Some(source) = SOURCE.get_or_init(|| {
        std::env::var_os("BA_VERIFIED_ANYHOW").and_then(|path| std::fs::canonicalize(path).ok())
    }) else {
        return false;
    };
    let file = tcx.sess.source_map().lookup_char_pos(tcx.def_span(id).lo()).file;
    file.name.clone().into_local_path().and_then(|path| std::fs::canonicalize(path).ok()).as_ref() == Some(source)
}

pub fn any_error(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    ty.ty_adt_def().is_some_and(|def| is_any_error(tcx, def.did()))
}

pub fn is_io_error(tcx: TyCtxt<'_>, id: DefId) -> bool {
    in_std_io(tcx, id, "Error")
}


// A trait whose only implementation in the whole crate graph is a single
// blanket over a bare type parameter can never have a competing concrete
// witness: coherence rejects every overlapping impl for the covered types,
// so each dispatch on a covered receiver selects the blanket. Forwarding
// rows can reproduce only the trait default bodies, which is sound exactly
// when the blanket itself implements no items.
pub fn unique_blanket_trait(tcx: TyCtxt<'_>, tr: DefId) -> bool {
    let mut impls = tcx.all_impls(tr);
    let Some(imp) = impls.next() else {
        return false;
    };
    if impls.next().is_some() {
        return false;
    }
    let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
    matches!(self_ty.kind(), ty::Param(_))
}

pub fn is_io_error_kind(tcx: TyCtxt<'_>, id: DefId) -> bool {
    in_std_io(tcx, id, "ErrorKind")
}

const ROW_CURSOR: &str = "pub struct BaRowCursor<T> { rows: [T], front: u64, back: u64 }";
