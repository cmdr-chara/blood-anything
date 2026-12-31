use super::{Lower, block};
use crate::program::{Key, inherent_slice_method, local_path_binding, strip_trivial_hir};
use crate::types::{Types, array_len, ident};
use hir::{Expr, ExprKind as E, Mutability, PatKind, UnOp};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind, PointerCoercion};
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt};
use rustc_span::def_id::DefId;

#[derive(Clone, Copy)]
pub(super) struct TransparentArray<'tcx> {
    pub wrapper: Ty<'tcx>,
    pub element: Ty<'tcx>,
    pub field: rustc_span::Symbol,
    pub width: u64,
}

// A repr(transparent) struct whose only field is a fixed array has exactly
// the array's layout. A pointer to that many contiguous elements can
// therefore be viewed as the wrapper. Blood cannot express the memory
// reinterpretation, but it can copy the same elements into the same typed
// value; for plain Copy elements this is observationally identical to a
// shared read of the cast reference.
pub(super) fn transparent_array<'tcx>(
    tcx: TyCtxt<'tcx>,
    ty: Ty<'tcx>,
) -> Option<TransparentArray<'tcx>> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if !def.repr().transparent() || !def.is_struct() || def.has_dtor(tcx) {
        return None;
    }
    let variant = def.non_enum_variant();
    if variant.fields.len() != 1 {
        return None;
    }
    let field = variant.fields.iter().next()?;
    let field_ty = tcx
        .type_of(field.did)
        .instantiate(tcx, args)
        .skip_normalization();
    let ty::Array(element, len) = field_ty.kind() else {
        return None;
    };
    let width = array_len(tcx, *len)?;
    (width > 0 && width <= 64).then_some(TransparentArray {
        wrapper: ty,
        element: *element,
        field: field.name,
        width,
    })
}

struct ArrayRegroup<'tcx> {
    call: hir::HirId,
    source: &'tcx Expr<'tcx>,
    length: &'tcx Expr<'tcx>,
    layout: TransparentArray<'tcx>,
    pack: bool,
}

// A shared view can change element types without changing the underlying
// storage. Blood cannot lend that storage under the new type. Use the same
// owned snapshot ABI as other returned shared data, only for Copy elements
// and an exact whole-array prefix. Mutable casts require a real writeback.
fn array_regroup<'tcx>(
    tcx: TyCtxt<'tcx>,
    key: Key<'tcx>,
    env: ty::TypingEnv<'tcx>,
    mode: Mutability,
) -> Option<ArrayRegroup<'tcx>> {
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = super::Checked {
        tcx,
        raw: tcx.typeck_body(body.id()),
        args: key.args,
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let call = strip_trivial_hir(block.expr?);
    let E::Call(fun, [pointer, length]) = call.kind else {
        return None;
    };
    let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let (constructor, pointer_method) = match mode {
        Mutability::Not => (rustc_span::sym::slice_from_raw_parts, "as_ptr"),
        Mutability::Mut => (rustc_span::sym::slice_from_raw_parts_mut, "as_mut_ptr"),
    };
    if !matches!(fun.kind, E::Path(_)) || !tcx.is_diagnostic_item(constructor, id)
    {
        return None;
    }
    let E::Cast(ptr, _) = pointer.kind else {
        return None;
    };
    let E::MethodCall(_, source, [], _) = ptr.kind else {
        return None;
    };
    let input = local_path_binding(&check, source)?;
    if !body.params.iter().any(|p| {
        matches!(p.pat.kind,
        hir::PatKind::Binding(hir::BindingMode::NONE, binding, _, None) if binding == input)
    }) || !inherent_slice_method(tcx, check.type_dependent_def_id(ptr.hir_id)?, &[pointer_method])
    {
        return None;
    }
    let ty::Ref(_, slice, access) = *check.expr_ty(source).kind() else {
        return None;
    };
    let ty::Slice(src) = *slice.kind() else {
        return None;
    };
    let ty::Slice(dst) = *check.expr_ty(call).peel_refs().kind() else {
        return None;
    };
    if access != mode
        || !matches!(*check.expr_ty(pointer).kind(), ty::RawPtr(t, m) if t == dst && m == mode)
        || !tcx.type_is_copy_modulo_regions(env, src)
        || !tcx.type_is_copy_modulo_regions(env, dst)
    {
        return None;
    }

    let size = match block.stmts {
        [] => length,
        [stmt] => {
            let hir::StmtKind::Let(local) = stmt.kind else {
                return None;
            };
            let hir::PatKind::Binding(hir::BindingMode::NONE, id, _, None) = local.pat.kind else {
                return None;
            };
            if local_path_binding(&check, length)? != id {
                return None;
            }
            local.init?
        }
        _ => return None,
    };
    let E::Binary(op, len, width) = strip_trivial_hir(size).kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [], _) = len.kind else {
        return None;
    };
    let E::Lit(lit) = width.kind else { return None };
    let rustc_ast::LitKind::Int(n, _) = lit.node else {
        return None;
    };
    if local_path_binding(&check, receiver)? != input
        || !inherent_slice_method(tcx, check.type_dependent_def_id(len.hir_id)?, &["len"])
    {
        return None;
    }
    let (wrapper, element, pack) = match op.node {
        hir::BinOpKind::Div => (dst, src, true),
        hir::BinOpKind::Mul => (src, dst, false),
        _ => return None,
    };
    let layout = transparent_array(tcx, wrapper)?;
    if layout.element != element || n.get() != u128::from(layout.width) {
        return None;
    }
    Some(ArrayRegroup {
        call: call.hir_id,
        source,
        length,
        layout,
        pack,
    })
}


pub(super) fn mutable_pack_width<'tcx>(
    tcx: TyCtxt<'tcx>,
    key: Key<'tcx>,
    source: Ty<'tcx>,
    target: Ty<'tcx>,
) -> Option<u64> {
    let group = array_regroup(tcx, key, ty::TypingEnv::fully_monomorphized(), Mutability::Mut)?;
    (group.pack && group.layout.wrapper == target && group.layout.element == source)
        .then_some(group.layout.width)
}

// A scalar transparent view requires a checked full row. Resolve the
// standard assertion and both slice methods on the very same parameter.
fn checked_mutable_row<'tcx>(
    tcx: TyCtxt<'tcx>,
    key: Key<'tcx>,
    wrapper: Ty<'tcx>,
) -> Option<TransparentArray<'tcx>> {
    let layout = transparent_array(tcx, wrapper)?;
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = tcx.typeck_body(body.id());
    let [param] = body.params else { return None };
    let PatKind::Binding(hir::BindingMode::NONE, input, _, None) = param.pat.kind else {
        return None;
    };
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let [stmt] = block.stmts else { return None };
    let hir::StmtKind::Semi(assertion) = stmt.kind else {
        return None;
    };
    let assertion = strip_trivial_hir(assertion);
    let E::Match(head, [arm], _) = assertion.kind else {
        return None;
    };
    // A formatted failure message may evaluate arbitrary user code.
    let E::If(_, failure, None) = strip_trivial_hir(arm.body).kind else {
        return None;
    };
    let E::Block(failure, _) = failure.kind else {
        return None;
    };
    let hir::StmtKind::Semi(panic) = failure.stmts.last()?.kind else {
        return None;
    };
    let E::Call(_, [_, _, _, message]) = panic.kind else {
        return None;
    };
    let E::Path(ref path) = message.kind else {
        return None;
    };
    if !matches!(check.qpath_res(path, message.hir_id),
        hir::def::Res::Def(hir::def::DefKind::Ctor(..), ctor)
            if tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionNone))
    {
        return None;
    }
    let E::Tup([left, right]) = head.kind else {
        return None;
    };
    let E::AddrOf(_, Mutability::Not, len) = left.kind else {
        return None;
    };
    let E::AddrOf(_, Mutability::Not, width) = right.kind else {
        return None;
    };
    let E::Lit(lit) = width.kind else { return None };
    let rustc_ast::LitKind::Int(n, _) = lit.node else {
        return None;
    };
    let E::MethodCall(_, receiver, [], _) = len.kind else {
        return None;
    };
    let tail = strip_trivial_hir(block.expr?);
    let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, place) = tail.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, cast) = place.kind else {
        return None;
    };
    let E::Cast(pointer, _) = cast.kind else {
        return None;
    };
    let E::MethodCall(_, source, [], _) = pointer.kind else {
        return None;
    };
    let assertion_macro = assertion.span.macro_backtrace().next()?.macro_def_id?;
    if !tcx.is_diagnostic_item(
        rustc_span::Symbol::intern("assert_eq_macro"),
        assertion_macro,
    ) || n.get() != u128::from(layout.width)
        || local_path_binding(check, receiver)? != input
        || local_path_binding(check, source)? != input
        || !inherent_slice_method(tcx, check.type_dependent_def_id(len.hir_id)?, &["len"])
        || !inherent_slice_method(
            tcx,
            check.type_dependent_def_id(pointer.hir_id)?,
            &["as_mut_ptr"],
        )
        || !matches!(*check.expr_ty(cast).kind(), ty::RawPtr(t, Mutability::Mut) if t == wrapper)
    {
        return None;
    }
    Some(layout)
}

// Keep the actual lender in its original element type. Blood has no
// mutable slice reinterpretation, so reads and writes translate an index
// through the proved transparent layout. Never expose an incomplete row.
pub(crate) fn mutable_regroup<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    f: &mut crate::program::Function<'tcx>,
) -> Option<String> {
    let [input] = sig.inputs() else { return None };
    let ty::Ref(input_region, input, Mutability::Mut) = *input.kind() else {
        return None;
    };
    let ty::Ref(output_region, output, Mutability::Mut) = *sig.output().kind() else {
        return None;
    };
    let ty::Slice(src) = *input.kind() else {
        return None;
    };
    let tcx = types.tcx;
    if input_region != output_region
        || sig.safety().is_unsafe()
        || key.args.is_some()
        || tcx.generics_of(key.id).count() != 1
    {
        return None;
    }
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let (layout, pack, dst, single) = match *output.kind() {
        ty::Slice(dst) => {
            let group = array_regroup(tcx, key, env, Mutability::Mut)?;
            (group.layout, group.pack, dst, false)
        }
        ty::Adt(..)
            if tcx.type_is_copy_modulo_regions(env, src)
                && tcx.type_is_copy_modulo_regions(env, output) =>
        {
            (checked_mutable_row(tcx, key, output)?, true, output, true)
        }
        _ => return None,
    };
    let ty::Adt(def, args) = *layout.wrapper.kind() else {
        return None;
    };
    if !def.did().is_local()
        || args.len() != 1
        || args[0].as_type()? != layout.element
        || !layout.element.is_param(0)
        || (src, dst)
            != if pack {
                (layout.element, layout.wrapper)
            } else {
                (layout.wrapper, layout.element)
            }
    {
        return None;
    }
    let element = types.blood(layout.element).ok()?;
    let source = types.blood(src).ok()?;
    let target = types.blood(dst).ok()?;
    let width = layout.width;
    let field = ident(layout.field);
    let name = &f.name;
    let view = format!("BaRegroup_{name}");
    let bound = format!("{element}: Copy");
    let result = format!("{view}<{element}>");
    let (length, read, write) = if pack {
        let at = |j| format!("xs.data[i * {width} + {j}]");
        let values = (0..width).map(at).collect::<Vec<_>>().join(", ");
        let writes = (0..width)
            .map(|j| format!("{} = value.{field}[{j}]", at(j)))
            .collect::<Vec<_>>()
            .join("\n    ");
        (
            format!("slice.len() / {width}"),
            format!("{target} {{ {field}: [{values}] }}"),
            writes,
        )
    } else {
        let at = format!("xs.data[i / {width}].{field}[i % {width}]");
        (
            format!("slice.len() * {width}"),
            at.clone(),
            format!("{at} = value"),
        )
    };
    let declaration = format!(
        "pub struct {result} {{ data: [{source}], length: u64 }}

pub fn baGet_{name}<{bound}>(xs: {result}, i: u64) -> {target} {{
    assert i < xs.length
    {read}
}}

pub fn baSet_{name}<{bound}>(mut xs: {result}, i: u64, value: {target}) {{
    assert i < xs.length
    {write}
}}"
    );
    types
        .witness_declarations
        .borrow_mut()
        .insert(view, declaration);
    f.params.push(("slice".into(), format!("[{source}]")));
    f.generics.push(bound);
    f.effects.mutable.insert(0);
    f.shared_view_input = Some(0);
    f.output = result.clone();
    let check = if single {
        format!("    assert slice.len() == {width}\n")
    } else {
        String::new()
    };
    Some(format!(
        "{{\n{check}    let n = {length}\n    {result} {{ data: slice, length: n }}\n}}"
    ))
}

pub(crate) struct VirtualSliceConversion<'tcx> {
    pub call: hir::HirId,
    pub element: Ty<'tcx>,
}

// A trait operation returning a shared slice is already virtual dispatch:
// using its witness does not assume how an implementation produces the
// slice. When that slice is immediately copied into owned Copy elements,
// the immutable input cannot change during the copy and the result is the
// same sequence a Rust shared reader would observe. This snapshots only a
// conversion returned directly by the enclosing function.
pub(crate) fn virtual_slice_conversion<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
) -> Option<VirtualSliceConversion<'tcx>> {
    let body = tcx.hir_maybe_body_owned_by(key.id.as_local()?)?;
    let check = super::Checked {
        tcx,
        raw: tcx.typeck_body(body.id()),
        args: key.args,
    };
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let tail = strip_trivial_hir(block.expr?);
    let E::Call(fun, args) = tail.kind else {
        return None;
    };
    let [_input] = args else {
        return None;
    };
    let ty::FnDef(method, method_args) = *check.expr_ty(fun).kind() else {
        return None;
    };
    tcx.trait_of_assoc(method)?;
    let declared = tcx
        .fn_sig(method)
        .instantiate_identity()
        .skip_normalization()
        .skip_binder();
    let [declared_input] = declared.inputs() else {
        return None;
    };
    let ty::Ref(input_region, _, hir::Mutability::Not) = *declared_input.kind() else {
        return None;
    };
    let ty::Ref(output_region, declared_output, hir::Mutability::Not) = declared.output().kind()
    else {
        return None;
    };
    if input_region != *output_region || !declared_output.is_slice() {
        return None;
    }
    let instantiated = tcx
        .fn_sig(method)
        .instantiate(tcx, method_args.skip_binder())
        .skip_normalization()
        .skip_binder();
    let ty::Ref(_, output_inner, hir::Mutability::Not) = instantiated.output().kind() else {
        return None;
    };
    let ty::Slice(element) = output_inner.kind() else {
        return None;
    };
    let ty::Ref(_, formal_input, hir::Mutability::Not) = instantiated.inputs()[0].kind() else {
        return None;
    };
    let ty::Slice(input_element) = formal_input.kind() else {
        return None;
    };
    let input_immutable = if let ty::Param(param) = input_element.kind() {
        types.sealed_scalar_param(key.id, param.index)
    } else if input_element.has_non_region_param()
        || matches!(input_element.kind(), ty::Alias(..))
    {
        types.sealed_scalar_type(*input_element)
    } else {
        types.snapshot_cloneable_data(*input_element)
    };
    if !input_immutable {
        return None;
    }
    let function_sig = match key.args {
        Some(args) => tcx.fn_sig(key.id).instantiate(tcx, args),
        None => tcx.fn_sig(key.id).instantiate_identity(),
    }
    .skip_normalization()
    .skip_binder();
    if function_sig.output().peel_refs() != instantiated.output().peel_refs() {
        return None;
    }
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    if !tcx.type_is_copy_modulo_regions(env, *element)
        || !types.snapshot_cloneable_data(*element)
        || crate::types::contains_opaque_trait_return(tcx, *element)
    {
        return None;
    }
    Some(VirtualSliceConversion {
        call: tail.hir_id,
        element: *element,
    })
}

pub(crate) fn returns_regrouped_slice<'tcx>(
    tcx: TyCtxt<'tcx>,
    types: &Types<'tcx>,
    key: Key<'tcx>,
) -> bool {
    // A caller returning this value cannot declare a borrowed result
    // either. Follow direct forwarding calls, including resolved trait
    // methods, and stop on recursive or external definitions.
    let mut current = key;
    let mut visited = std::collections::HashSet::new();
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    while visited.insert(current.id) && current.id.is_local() {
        if array_regroup(tcx, current, env, Mutability::Not).is_some()
            || virtual_slice_conversion(tcx, types, current).is_some()
        {
            return true;
        }
        let Some(body) = tcx.hir_maybe_body_owned_by(current.id.expect_local()) else {
            break;
        };
        let check = super::Checked {
            tcx,
            raw: tcx.typeck_body(body.id()),
            args: current.args,
        };
        let E::Block(block, _) = body.value.kind else {
            break;
        };
        let Some(tail) = block.expr.map(strip_trivial_hir) else {
            break;
        };
        if super::calls::pod_byte_snapshot(&check, tail).is_some()
            || super::calls::pod_byte_match(&check, tail)
        {
            return true;
        }
        let (mut id, mut args) = match tail.kind {
            E::Call(fun, _) => {
                let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
                    break;
                };
                (id, args.skip_binder())
            }
            E::MethodCall(..) => {
                let Some(id) = check.type_dependent_def_id(tail.hir_id) else {
                    break;
                };
                (id, check.node_args(tail.hir_id))
            }
            _ => break,
        };
        if tcx.trait_of_assoc(id).is_some() {
            let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, env, id, args) else {
                break;
            };
            id = instance.def_id();
            args = instance.args;
        }
        current = Key {
            id,
            args: Some(args),
            array_views: 0,
        };
    }
    false
}

struct PackedReader<'tcx> {
    owner: &'tcx Expr<'tcx>,
    reader: DefId,
    args: ty::GenericArgsRef<'tcx>,
    layout: TransparentArray<'tcx>,
}

enum ZipLane {
    Left(u64),
    Right,
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    // Prove the lender first, then the selected trait implementation. Only
    // a whole-array cast can expose the original lanes in place of pixels.
    fn packed_reader(&self, input: &'tcx Expr<'tcx>) -> Option<PackedReader<'tcx>> {
        let E::MethodCall(_, owner, [], _) = input.kind else {
            return None;
        };
        let tcx = self.tcx;
        let id = self.check.type_dependent_def_id(input.hir_id)?;
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let [param] = body.params else { return None };
        let E::Block(block, _) = body.value.kind else {
            return None;
        };
        let [stmt] = block.stmts else { return None };
        let hir::StmtKind::Let(local) = stmt.kind else {
            return None;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return None;
        };
        let source = local.init?;
        let E::MethodCall(_, receiver, [], _) = source.kind else {
            return None;
        };
        let tail = block.expr?;
        let E::Call(fun, [arg]) = tail.kind else {
            return None;
        };
        let check = super::Checked {
            tcx,
            raw: tcx.typeck_body(body.id()),
            args: Some(self.check.node_args(input.hir_id)),
        };
        let ty::FnDef(method, site) = *check.expr_ty(fun).kind() else {
            return None;
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let channels = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(check.expr_ty(source)))
            .ok()?;
        if !matches!(fun.kind, E::Path(_))
            || tcx.trait_of_assoc(method).is_none()
            || local_path_binding(&check, receiver)? != param.pat.hir_id
            || local_path_binding(&check, arg)? != key
            || !crate::program::builtin_reborrow(check.expr_adjustments(receiver))
            || !crate::program::builtin_reborrow(check.expr_adjustments(arg))
            || !check.expr_adjustments(source).is_empty()
            || !crate::program::builtin_reborrow(check.expr_adjustments(tail))
            || !crate::types::shared_slice(channels)
            || !crate::types::shared_slice(self.check.expr_ty(input))
        {
            return None;
        }
        let (implementation, args) = self.resolved(method, site.skip_binder());
        let cast = Key {
            id: implementation,
            args: Some(args),
            array_views: 0,
        };
        let group = array_regroup(tcx, cast, env, Mutability::Not)?;
        let layout = group.layout;
        let reader = check.type_dependent_def_id(source.hir_id)?;
        if !group.pack
            || !reader.is_local()
            || crate::program::track_caller(tcx, reader)
            || crate::program::track_caller(tcx, id)
            || !matches!(channels.peel_refs().kind(), ty::Slice(t) if *t == layout.element)
            || !matches!(self.check.expr_ty(input).peel_refs().kind(), ty::Slice(t) if *t == layout.wrapper)
        {
            return None;
        }
        Some(PackedReader {
            owner,
            reader,
            args: check.node_args(source.hir_id),
            layout,
        })
    }

    fn flatten_site(&self, expr: &'tcx Expr<'tcx>, key: hir::HirId) -> Option<hir::HirId> {
        match expr.kind {
            E::Call(_, args) => args.iter().find_map(|arg| self.flatten_site(arg, key)),
            E::MethodCall(_, receiver, [], _) if self.expr_local(receiver) == Some(key) => {
                let method = self.check.type_dependent_def_id(expr.hir_id)?;
                self.inherent_vec_method(method, &["into_flattened"])
                    .then_some(expr.hir_id)
            }
            E::MethodCall(_, receiver, [], _) => self.flatten_site(receiver, key),
            _ => None,
        }
    }

    // A capture-free array projection only permutes or repeats scalar
    // lanes. Resolve every output slot to one of the two input slices.
    fn zip_lanes(
        &self,
        callback: &'tcx Expr<'tcx>,
        layout: TransparentArray<'tcx>,
    ) -> Option<Vec<ZipLane>> {
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        if !self.tcx.closure_captures(closure.def_id).is_empty() {
            return None;
        }
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let PatKind::Tuple([left, right], _) = param.pat.kind else {
            return None;
        };
        let PatKind::Ref(left, ..) = left.kind else {
            return None;
        };
        let PatKind::Ref(right, ..) = right.kind else {
            return None;
        };
        let binding = |pat: &hir::Pat<'tcx>| match pat.kind {
            PatKind::Binding(hir::BindingMode::NONE, id, _, None) => Some(id),
            _ => None,
        };
        let scalar = binding(right)?;
        let E::Array(items) = body.value.kind else {
            return None;
        };
        items
            .iter()
            .map(|item| {
                if self.check.expr_ty(item) != layout.element
                    || !self.check.expr_adjustments(item).is_empty()
                {
                    return None;
                }
                if self.expr_local(item) == Some(scalar) {
                    return Some(ZipLane::Right);
                }
                let lane = match left.kind {
                    PatKind::TupleStruct(_, [array], _) => {
                        let PatKind::Slice(parts, None, []) = array.kind else {
                            return None;
                        };
                        let id = self.expr_local(item)?;
                        parts.iter().position(|part| binding(part) == Some(id))? as u64
                    }
                    PatKind::Binding(..) => {
                        let E::Index(array, index, _) = item.kind else {
                            return None;
                        };
                        let E::Field(base, field) = array.kind else {
                            return None;
                        };
                        let E::Lit(lit) = index.kind else { return None };
                        let rustc_ast::LitKind::Int(n, _) = lit.node else {
                            return None;
                        };
                        if field.name != layout.field
                            || self.expr_local(base)? != binding(left)?
                            || self.check.type_dependent_def_id(item.hir_id).is_some()
                        {
                            return None;
                        }
                        u64::try_from(n.get()).ok()?
                    }
                    _ => return None,
                };
                (lane < layout.width).then_some(ZipLane::Left(lane))
            })
            .collect()
    }

    // Fuse collect::<Vec<[T; N]>>() with its only use, into_flattened().
    // Read both slices once in source order before copying the shorter prefix.
    pub(super) fn flattened_slice_zip(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(collect) = local.init else {
            return Ok(None);
        };
        let E::MethodCall(_, map, [], _) = collect.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, zip, [callback], _) = map.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, iter, [right], _) = zip.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, input, [], _) = iter.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, other, [], _) = right.kind else {
            return Ok(None);
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = local.pat.kind else {
            return Ok(None);
        };
        let ty::Adt(def, params) = *self.check.expr_ty(collect).kind() else {
            return Ok(None);
        };
        if !self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
            || !self.program.types.global_allocator(params)
            || !self.check.expr_adjustments(collect).is_empty()
        {
            return Ok(None);
        }
        let ty::Array(element, size) = *params.type_at(0).kind() else {
            return Ok(None);
        };
        if !self.iterator_method(collect, "collect")
            || !self.iterator_method(map, "map")
            || !self.iterator_method(zip, "zip")
            || !self
                .check
                .type_dependent_def_id(iter.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(input))
            || !crate::types::shared_slice(self.check.expr_ty(right))
            || !self.check.expr_adjustments(right).is_empty()
            || !self.single_local_use(scope, key)
        {
            return Ok(None);
        }
        let Some(site) = scope.expr.and_then(|e| self.flatten_site(e, key)) else {
            return Ok(None);
        };
        let Some(PackedReader {
            owner,
            reader,
            args,
            layout,
        }) = self.packed_reader(input)
        else {
            return Ok(None);
        };
        let Some(lanes) = self.zip_lanes(callback, layout) else {
            return Ok(None);
        };
        let Some(second) = self.check.type_dependent_def_id(right.hir_id) else {
            return Ok(None);
        };
        if lanes.is_empty()
            || !second.is_local()
            || element != layout.element
            || array_len(self.tcx, size) != Some(lanes.len() as u64)
            || !matches!(self.check.expr_ty(right).peel_refs().kind(), ty::Slice(t) if *t == layout.element)
            || ![owner, other].iter().all(|e| {
                self.expr_local(e).is_some()
                    && matches!(self.check.expr_ty(e).kind(), ty::Ref(_, _, Mutability::Not))
                    && crate::program::builtin_reborrow(self.check.expr_adjustments(e))
            })
        {
            return Ok(None);
        }
        let (left, right) = if layout.element.has_non_region_param() {
            (
                self.inline_local_value(reader, args, &[owner])?,
                self.inline_local_value(second, self.check.node_args(right.hir_id), &[other])?,
            )
        } else {
            (
                self.invoke(self.call_key(reader, args)?, &[owner], None)?,
                self.expr(right)?,
            )
        };
        let ty = self.ty(layout.element)?;
        let packed = self.unique_local("baZipLeft".into());
        let scalars = self.unique_local("baZipRight".into());
        let count = self.unique_local("baZipCount".into());
        let at = self.unique_local("baZipAt".into());
        let out = self.local_name(key);
        let width = layout.width;
        let mut lines = vec![
            format!("let {packed}: [{ty}] = {left}"),
            format!("let {scalars}: [{ty}] = {right}"),
            format!("let {count}: u64 = {packed}.len() / {width}u64"),
            format!("if {scalars}.len() < {count} {{ {count} = {scalars}.len() }}"),
            format!(
                "let {out}: Vec<{ty}> = if {count} == 0 {{ [] }} else {{ Vec.filled<{ty}>({count} * {}u64, {scalars}[0].clone()) }}",
                lanes.len()
            ),
        ];
        let writes = lanes
            .iter()
            .enumerate()
            .map(|(index, lane)| {
                let src = match lane {
                    ZipLane::Left(k) => format!("{packed}[{at} * {width}u64 + {k}u64]"),
                    ZipLane::Right => format!("{scalars}[{at}]"),
                };
                format!(
                    "{out}[{at} * {}u64 + {index}u64] = {src}.clone()",
                    lanes.len()
                )
            })
            .collect::<Vec<_>>();
        lines.push(format!("for {at} in 0u64..{count} {}", block(&writes)));
        self.expr_substitutions.insert(site, out);
        Ok(Some(lines.join("\n")))
    }

    pub(super) fn regrouped_slice_return(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(group) = array_regroup(
            self.tcx,
            self.key,
            ty::TypingEnv::post_analysis(self.tcx, self.id),
            Mutability::Not,
        ) else {
            return Ok(None);
        };
        if strip_trivial_hir(expr).hir_id != group.call {
            return Ok(None);
        }
        let src = self.expr(group.source)?;
        let len = self.expr(group.length)?;
        let result = self.unique_local("baRegrouped".into());
        let index = self.unique_local("baRegroupIndex".into());
        let layout = group.layout;
        let field = ident(layout.field);
        let width = layout.width;
        let limit = self.unique_local("baRegroupLength".into());
        let push = if group.pack {
            let wrapper = self.ty(layout.wrapper)?;
            let values = (0..width)
                .map(|offset| format!("{src}[{index} * {width} + {offset}]"))
                .collect::<Vec<_>>()
                .join(", ");
            format!("{result}.push({wrapper} {{ {field}: [{values}] }})")
        } else {
            format!("{result}.push({src}[{index} / {width}].{field}[{index} % {width}].clone())")
        };
        let output = &self.program.functions[&self.key].output;
        Ok(Some(block(&[
            format!("let {limit}: u64 = {len}"),
            format!("let {result}: {output} = []"),
            format!("let {index}: u64 = 0"),
            format!(
                "while {index} < {limit} {}",
                block(&[push, format!("{index} = {index} + 1")])
            ),
            result,
        ])))
    }

    pub(super) fn virtual_slice_conversion_return(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(conversion) = virtual_slice_conversion(
            self.tcx,
            &self.program.types,
            self.key,
        ) else {
            return Ok(None);
        };
        if strip_trivial_hir(expr).hir_id != conversion.call {
            return Ok(None);
        }
        let converted = self.direct_value(expr)?;
        let element = self.ty(conversion.element)?;
        let view = self.unique_local("baVirtualSlice".into());
        let output = &self.program.functions[&self.key].output;
        let input = format!("let {view}: [{element}] = {converted}");
        if !conversion.element.has_non_region_param()
            && !matches!(conversion.element.kind(), ty::Alias(..))
        {
            // A monomorphic structural Copy value already has Blood's bitwise
            // slice snapshot; no virtual Copy witness is needed in the
            // specialized body.
            return Ok(Some(block(&[input, format!("{view}.to_vec()")])));
        }
        let copy = self.copy_witness(conversion.element)?;
        let result = self.unique_local("baVirtualSliceItems".into());
        let at = self.unique_local("baVirtualSliceAt".into());
        Ok(Some(block(&[
            input,
            format!("let {result}: {output} = []"),
            format!("let {at}: u64 = 0"),
            format!(
                "while {at} < {view}.len() {}",
                block(&[
                    format!("{result}.push({copy}.copy_value({view}[{at}]))"),
                    format!("{at} = {at} + 1"),
                ])
            ),
            result,
        ])))
    }

    // Recognize `*(slice.as_ptr() as *const Wrapper)` by its memory
    // operation, not by any enclosing function. The inherent slice method,
    // both raw-pointer mutabilities and the transparent field layout carry
    // the semantics.
    fn transparent_slice_cast(
        &self,
        cast: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, TransparentArray<'tcx>)> {
        let E::Cast(inner, _) = cast.kind else {
            return None;
        };
        let ty::RawPtr(pointee, cast_mutability) = self.check.expr_ty(cast).kind() else {
            return None;
        };
        if cast_mutability.is_mut() {
            return None;
        }
        let layout = transparent_array(self.tcx, *pointee)?;
        let mut cursor = inner;
        while let E::DropTemps(inner) | E::Use(inner, _) = cursor.kind {
            cursor = inner;
        }
        let E::MethodCall(_, receiver, [], _) = cursor.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(cursor.hir_id)?;
        // Only the inherent shared slice pointer is an immutable snapshot:
        // another as_ptr method, a mutable raw pointer, or a different pointee
        // can carry writes or unrelated memory rather than the array field.
        if self.tcx.item_name(method).as_str() != "as_ptr" {
            return None;
        }
        let Some(imp) = self.tcx.impl_of_assoc(method) else {
            return None;
        };
        if self.tcx.impl_opt_trait_ref(imp).is_some() {
            return None;
        }
        let impl_self = self
            .tcx
            .type_of(imp)
            .instantiate_identity()
            .skip_normalization();
        if !impl_self.is_slice() {
            return None;
        }
        let ty::RawPtr(pointed_element, pointer_mutability) = self.check.expr_ty(cursor).kind()
        else {
            return None;
        };
        if pointer_mutability.is_mut() || *pointed_element != layout.element {
            return None;
        }
        let ty::Slice(element) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return None;
        };
        if *element != layout.element || !self.program.types.is_copy(layout.element) {
            return None;
        }
        Some((receiver, layout))
    }

    pub(super) fn transparent_slice_value(
        &mut self,
        cast: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((receiver, layout)) = self.transparent_slice_cast(cast) else {
            return Ok(None);
        };
        let source_code = self.expr(receiver)?;
        self.transparent_array_value(layout, source_code).map(Some)
    }

    pub(super) fn transparent_array_value(
        &mut self,
        layout: TransparentArray<'tcx>,
        source_code: String,
    ) -> Result<String, String> {
        let source = self.unique_local("baTransparent".into());
        let element = self.ty(layout.element)?;
        let wrapper = self.ty(layout.wrapper)?;
        let values = (0..layout.width)
            .map(|index| format!("{source}[{index}]"))
            .collect::<Vec<_>>()
            .join(", ");
        Ok(block(&[
            format!("let {source}: [{element}] = {source_code}"),
            format!(
                "{wrapper} {{ {}: [{values}] }}",
                ident(layout.field)
            ),
        ]))
    }

    // A structural array place whose evaluation has no effect.
    // Field projection through references to structs is built-in; custom
    // overloaded dereferences, indexing and method calls are rejected because
    // their effects would move from pointer construction to the later use.
    fn byte_buffer_place(&self, expr: &'tcx Expr<'tcx>) -> bool {
        // Only compiler dereferences, the method receiver borrow and array
        // unsizing are effect-free. An overloaded DerefMut can run arbitrary
        // code and can also select a different referent when reevaluated.
        if !self.check.expr_adjustments(expr).iter().all(|adjustment| {
            matches!(
                adjustment.kind,
                Adjust::Deref(DerefAdjustKind::Builtin)
                    | Adjust::Borrow(_)
                    | Adjust::Pointer(PointerCoercion::Unsize)
            )
        }) {
            return false;
        }
        match expr.kind {
            E::Path(ref path) => {
                let hir::def::Res::Local(key) = self.check.qpath_res(path, expr.hir_id) else {
                    return false;
                };
                // Owned locals can be moved or dropped after the raw pointer
                // is constructed while the pointee allocation remains valid
                // (notably Vec). Reevaluating the Rust local would no longer
                // prove the same base, so this limited proof accepts only an
                // immutable reference parameter root such as `self`. Fields
                // below that referent stay in the same allocation; reference
                // fields themselves are rejected above because they can be
                // reseated. Other roots remain conservative TODOs.
                if !matches!(self.check.expr_ty(expr).kind(), ty::Ref(_, inner, Mutability::Mut) if !inner.is_ref()) {
                    return false;
                }
                let body = self.tcx.hir_body_owned_by(self.id.expect_local());
                body.params.iter().any(|param| {
                    param.pat.hir_id == key
                        && matches!(
                            param.pat.kind,
                            hir::PatKind::Binding(hir::BindingMode::NONE, ..)
                        )
                })
            }
            E::Field(base, _) => {
                // A reference stored in a field can likewise be reseated.
                // Plain owned fields remain at the same storage even if their
                // contents are overwritten.
                if self.check.expr_ty(expr).is_ref() {
                    return false;
                }
                let owner = self.check.expr_ty(base).peel_refs();
                matches!(owner.kind(), ty::Adt(def, _) if def.is_struct())
                    && self.byte_buffer_place(base)
            }
            E::DropTemps(inner) | E::Use(inner, _) => self.byte_buffer_place(inner),
            _ => false,
        }
    }

    // Count paths before lowering. Some discarded expressions never reach
    // expr(), and a capture in a closure is also a use of the local.
    pub(super) fn single_local_use(&self, block: &'tcx hir::Block<'tcx>, key: hir::HirId) -> bool {
        self.local_use_count(block, key) == 1
    }

    pub(super) fn local_use_count(&self, block: &'tcx hir::Block<'tcx>, key: hir::HirId) -> usize {
        struct Uses<'a, 'tcx> {
            tcx: TyCtxt<'tcx>,
            check: &'a ty::TypeckResults<'tcx>,
            key: hir::HirId,
            count: usize,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for Uses<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if let E::Closure(closure) = expr.kind {
                    self.visit_expr(self.tcx.hir_body(closure.body).value);
                } else if let E::Path(ref path) = expr.kind {
                    if self.check.qpath_res(path, expr.hir_id) == hir::def::Res::Local(self.key) {
                        self.count += 1;
                    }
                } else {
                    hir::intravisit::walk_expr(self, expr);
                }
            }
        }
        let mut uses = Uses { tcx: self.tcx, check: &self.check, key, count: 0 };
        hir::intravisit::walk_block(&mut uses, block);
        uses.count
    }

    // Prove the raw-pointer chain `slice.as_mut_ptr().cast::<P>()`, where
    // `P` is an associated type whose every closed-world implementation is a
    // fixed array of genuine MaybeUninit<u8>. The cast itself is only a
    // provenance fact: no Blood value represents the raw pointer.
    pub(super) fn byte_buffer_cast_source(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let expr = strip_trivial_hir(expr);
        let E::MethodCall(_, cast_input, [], _) = expr.kind else {
            return None;
        };
        let cast = self.check.type_dependent_def_id(expr.hir_id)?;
        if !self
            .tcx
            .is_diagnostic_item(rustc_span::sym::ptr_cast, cast)
        {
            return None;
        }
        let ty::RawPtr(pointee, Mutability::Mut) = self.check.raw.expr_ty(expr).kind() else {
            return None;
        };
        let ty::Alias(_, alias) = pointee.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return None;
        };
        let owner = self.tcx.parent(assoc);
        let capacity = self.program.types.byte_assoc_capacity(owner, assoc)?;

        let cast_input = strip_trivial_hir(cast_input);
        let E::MethodCall(_, source, [], _) = cast_input.kind else {
            return None;
        };
        let as_mut_ptr = self.check.type_dependent_def_id(cast_input.hir_id)?;
        if !self.inherent_slice_method(as_mut_ptr, &["as_mut_ptr"]) {
            return None;
        }
        let ty::RawPtr(element, Mutability::Mut) = self.check.expr_ty(cast_input).kind() else {
            return None;
        };
        if !crate::types::maybe_uninit_u8(self.tcx, *element) {
            return None;
        }
        let ty::Ref(_, adjusted_pointee, Mutability::Mut) =
            self.check.expr_ty_adjusted(source).kind()
        else {
            return None;
        };
        let ty::Slice(adjusted_element) = adjusted_pointee.kind() else {
            return None;
        };
        if *adjusted_element != *element || !self.byte_buffer_place(source) {
            return None;
        }
        // The cast is valid only when the storage backing the pointer is at
        // least as large as every closed-world associated buffer. Array
        // unsizing erases that extent from the adjusted receiver type, so use
        // the unadjusted place type. Dynamically sized slices are sound Rust
        // uses only under a separate runtime/unsafe proof and remain TODO.
        let ty::Array(_, storage_len) = self.check.expr_ty(source).kind() else {
            return None;
        };
        let Some(storage_width) = array_len(self.tcx, *storage_len) else {
            return None;
        };
        (capacity <= storage_width).then_some(source)
    }

    // Prove `slice.as_ptr().cast::<u8>()` or the mutable form when the slice
    // elements are genuine MaybeUninit<u8>. Unlike the associated-buffer
    // proof above, the target is the byte element itself: the whole backing
    // storage is passed as a mutable/initialized view and the callee contract
    // determines the initialized prefix. Only effect-free structural places
    // are accepted because the raw pointer may be consumed after construction.
    pub(super) fn byte_raw_pointer_source(
        &self,
        expr: &'tcx Expr<'tcx>,
        mutability: Mutability,
    ) -> Option<&'tcx Expr<'tcx>> {
        let expr = strip_trivial_hir(expr);
        let E::MethodCall(_, cast_input, [], _) = expr.kind else {
            return None;
        };
        let cast = self.check.type_dependent_def_id(expr.hir_id)?;
        let cast_item = match mutability {
            Mutability::Mut => rustc_span::sym::ptr_cast,
            Mutability::Not => rustc_span::sym::const_ptr_cast,
        };
        if !self.tcx.is_diagnostic_item(cast_item, cast) {
            return None;
        }
        let ty::RawPtr(pointee, mutability_of_pointer) = *self.check.raw.expr_ty(expr).kind()
        else {
            return None;
        };
        if pointee != self.tcx.types.u8 || mutability_of_pointer != mutability {
            return None;
        }
        let cast_input = strip_trivial_hir(cast_input);
        let E::MethodCall(_, source, [], _) = cast_input.kind else {
            return None;
        };
        let as_ptr = self.check.type_dependent_def_id(cast_input.hir_id)?;
        let name = match mutability {
            Mutability::Mut => "as_mut_ptr",
            Mutability::Not => "as_ptr",
        };
        if !self.inherent_slice_method(as_ptr, &[name]) {
            return None;
        }
        let ty::RawPtr(element, element_mutability) = *self.check.expr_ty(cast_input).kind() else {
            return None;
        };
        if element_mutability != mutability || !crate::types::maybe_uninit_u8(self.tcx, element) {
            return None;
        }
        if !self.byte_buffer_place(source) {
            return None;
        }
        Some(source)
    }

    // Resolve `core::slice::from_raw_parts(ptr, len)` when the pointer is the
    // proven immutable byte view of a MaybeUninit<u8> backing slice. The
    // caller still decides how the resulting bytes are consumed; this helper
    // only proves element type, origin and input shape with rustc types.
    pub(super) fn raw_parts_byte_source(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let expr = strip_trivial_hir(expr);
        let E::Call(fun, [ptr, len]) = expr.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_))
            || !self
                .tcx
                .is_diagnostic_item(rustc_span::sym::slice_from_raw_parts, id)
        {
            return None;
        }
        let output_ty = self.check.expr_ty(expr).peel_refs();
        if !matches!(output_ty.kind(), ty::Slice(element) if *element == self.tcx.types.u8)
            || !self.check.expr_ty(len).is_usize()
        {
            return None;
        }
        let source = self.byte_raw_pointer_source(ptr, Mutability::Not)?;
        Some((source, len))
    }

    // The only supported use of that provenance is the unique direct mutable
    // reborrow `&mut *ptr` feeding a trait operation whose formal input is
    // the proven associated buffer type. Removing the entry makes a second
    // use of the raw pointer fail conservatively instead of aliasing a view.
    pub(super) fn byte_buffer_cast_key(&self, expr: &'tcx Expr<'tcx>) -> Option<hir::HirId> {
        let expr = strip_trivial_hir(expr);
        let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, deref) = expr.kind else {
            return None;
        };
        let deref = strip_trivial_hir(deref);
        let E::Unary(UnOp::Deref, pointer) = deref.kind else {
            return None;
        };
        let pointer = strip_trivial_hir(pointer);
        let E::Path(ref path) = pointer.kind else {
            return None;
        };
        let hir::def::Res::Local(key) = self.check.qpath_res(path, pointer.hir_id) else {
            return None;
        };
        // A single HIR use in a loop can consume the pointer repeatedly.
        if self.tcx.hir_parent_iter(pointer.hir_id).any(|(_, node)| {
            matches!(node, hir::Node::Expr(Expr { kind: E::Loop(..) | E::Closure(..), .. }))
        }) {
            return None;
        }
        self.byte_buffer_casts.contains_key(&key).then_some(key)
    }

    pub(super) fn byte_buffer_cast_arg(&mut self, expr: &'tcx Expr<'tcx>) -> Result<String, String> {
        let key = self.byte_buffer_cast_key(expr).ok_or("associated buffer provenance")?;
        let source = self.byte_buffer_casts.remove(&key).ok_or("consumed associated buffer")?;
        let base = self.expr(source)?;
        // Specialization normalizes the projection to a fixed array. Pass
        // only that prefix to the concrete callee's mutable view variant.
        if let ty::Array(_, len) = self.check.expr_ty(expr).peel_refs().kind() {
            let count = array_len(self.tcx, *len).ok_or("associated buffer length")?;
            return Ok(format!("baTryArrayMut({count}, mut {base}[0u64..{count}])"));
        }
        Ok(format!("({base})[..]"))
    }

    pub(super) fn byte_buffer_projection(&self, ty: Ty<'tcx>) -> Option<DefId> {
        let ty::Ref(_, pointee, Mutability::Mut) = ty.kind() else {
            return None;
        };
        let ty::Alias(_, alias) = pointee.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return None;
        };
        self.program.types.byte_assoc_capacity(self.tcx.parent(assoc), assoc)?;
        Some(assoc)
    }
}
