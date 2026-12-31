use super::*;
use crate::program::NestedProjection;
use crate::types::{
    Types, projection_name, projection_owner_name, result_parts,
    trait_includes, trait_name, type_param_name,
};
use rustc_middle::ty::{TypeFoldable, TypeVisitableExt};

// The witness implementation substitutes only method-owned type arguments.
// Trait parameters and associated types are resolved by the witness itself.
pub(super) fn method_type_arguments<'tcx>(
    tcx: TyCtxt<'tcx>,
    method: DefId,
    site: ty::GenericArgsRef<'tcx>,
) -> Vec<(String, Ty<'tcx>)> {
    tcx.generics_of(method)
        .own_params
        .iter()
        .filter_map(|param| {
            if !matches!(param.kind, ty::GenericParamDefKind::Type { .. }) {
                return None;
            }
            let actual = site.get(param.index as usize)?.as_type()?;
            Some((type_param_name(param.name, param.index), actual))
        })
        .collect()
}

// Recognize a default that copies *self, forwards its arguments to a
// required method on that copy and returns it. Blood treats a local bound
// to a read parameter as a view, so this body needs an owned Copy receiver.
pub(crate) fn copied_callback<'tcx>(
    types: &crate::types::Types<'tcx>,
    id: DefId,
    body: &'tcx hir::Body<'tcx>,
) -> Option<DefId> {
    let tcx = types.tcx;
    let owner = tcx.trait_of_assoc(id)?;
    if !owner.is_local()
        || tcx.generics_of(owner).count() != 1
        || tcx.generics_of(id).own_params.is_empty()
        || !tcx.type_is_copy_modulo_regions(
            ty::TypingEnv::post_analysis(tcx, id),
            tcx.types.self_param,
        )
    {
        return None;
    }
    let E::Block(block, _) = body.value.kind else {
        return None;
    };
    let [binding, statement] = block.stmts else {
        return None;
    };
    let StmtKind::Let(local) = binding.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, result, _, None) = local.pat.kind else {
        return None;
    };
    let E::Unary(UnOp::Deref, receiver) = local.init?.kind else {
        return None;
    };
    let StmtKind::Semi(call) = statement.kind else {
        return None;
    };
    let E::MethodCall(_, target, args, _) = call.kind else {
        return None;
    };
    let check = tcx.typeck_body(body.id());
    let path = |expr: &Expr<'tcx>| {
        if let E::Path(ref path) = expr.kind
            && let Res::Local(key) = check.qpath_res(path, expr.hir_id)
        {
            Some(key)
        } else {
            None
        }
    };
    if path(target)? != result
        || path(block.expr?)? != result
        || args.len() + 1 != body.params.len()
    {
        return None;
    }
    for (param, arg) in body
        .params
        .iter()
        .zip(std::iter::once(receiver).chain(args))
    {
        let PatKind::Binding(_, key, _, None) = param.pat.kind else {
            return None;
        };
        if path(arg)? != key {
            return None;
        }
    }
    let method = check.type_dependent_def_id(call.hir_id)?;
    if tcx.trait_of_assoc(method) != Some(owner) || tcx.defaultness(method).has_value() {
        return None;
    }
    // The two signatures must agree exactly except for receiver mutability
    // and result. No closure, unrelated type parameter or extra bound can
    // become part of the operation via the call site.
    let signature = |item| {
        tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(item).instantiate_identity().skip_normalization(),
        )
    };
    let from = signature(id);
    let to = signature(method);
    let this = tcx.types.self_param;
    if !matches!(from.inputs()[0].kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == this)
        || !matches!(to.inputs()[0].kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == this)
        || from.output() != this
        || !to.output().is_unit()
        || from.inputs()[1..] != to.inputs()[1..]
        || tcx.generics_of(id).own_params.len() != tcx.generics_of(method).own_params.len()
    {
        return None;
    }
    if !callback_bounds(tcx, id, owner, from.inputs())
        || !callback_bounds(tcx, method, owner, to.inputs())
    {
        return None;
    }
    Some(method)
}

// Each type parameter must occur as a plain value, constrained only by
// FnMut(Self::Item, ...) -> Self::Item with a Copy item of this trait.
pub(crate) fn callback_bounds<'tcx>(
    tcx: TyCtxt<'tcx>,
    item: DefId,
    owner: DefId,
    inputs: &[Ty<'tcx>],
) -> bool {
    let mut callbacks = HashSet::new();
    for ty in &inputs[1..] {
        match ty.kind() {
            ty::Param(p) if p.index != 0 => {
                callbacks.insert(p.index);
            }
            ty::Ref(_, t, hir::Mutability::Not) if *t == tcx.types.self_param => (),
            _ => return false,
        }
    }
    if callbacks.len() != tcx.generics_of(item).own_params.len() {
        return false;
    }
    let mut outputs = callbacks.clone();
    for (clause, _) in tcx.explicit_clauses_of(item).clauses {
        if let Some(bound) = clause.as_trait_clause() {
            let bound = bound.skip_binder();
            if tcx.is_lang_item(bound.def_id(), crate::LangItem::Sized) {
                continue;
            }
            if !matches!(bound.self_ty().kind(), ty::Param(p) if callbacks.remove(&p.index))
                || tcx.fn_trait_kind_from_def_id(bound.def_id()) != Some(ty::ClosureKind::FnMut)
            {
                return false;
            }
        } else if let Some(bound) = clause.as_projection_clause() {
            let bound = bound.skip_binder();
            if !tcx.is_lang_item(tcx.parent(bound.def_id()), crate::LangItem::FnOnce)
                || !matches!(bound.projection_term.self_ty().kind(), ty::Param(p) if outputs.remove(&p.index))
            {
                return false;
            }
            let Some(output) = bound.term.as_type() else {
                return false;
            };
            let ty::Alias(_, alias) = output.kind() else {
                return false;
            };
            let ty::AliasTyKind::Projection { def_id } = alias.kind else {
                return false;
            };
            let ty::Tuple(args) = bound.projection_term.args.type_at(1).kind() else {
                return false;
            };
            if tcx.parent(def_id) != owner
                || alias.args.len() != 1
                || alias.args.type_at(0) != tcx.types.self_param
                || !crate::types::projection_copy(tcx, def_id)
                || args.is_empty()
                || args.iter().any(|ty| ty != output)
            {
                return false;
            }
        } else {
            return false;
        }
    }
    callbacks.is_empty() && outputs.is_empty()
}

fn numeric_literal(expr: &Expr<'_>) -> bool {
    match expr.kind {
        E::Lit(lit) => matches!(lit.node, LitKind::Int(..) | LitKind::Float(..)),
        E::Unary(UnOp::Neg, inner) => numeric_literal(inner),
        E::DropTemps(inner) | E::Use(inner, _) => numeric_literal(inner),
        _ => false,
    }
}

// In `trait Family<S> { type Stream: From<S>; }`, a projected conversion
// takes the witness parameter S, even if the caller named it differently.
// Recover the slot from the declaration, rejecting ambiguous substitutions.
fn projected_from_source<'tcx>(
    types: &Types<'tcx>,
    tr: DefId,
    site: ty::GenericArgsRef<'tcx>,
    assoc: DefId,
) -> Option<String> {
    let tcx = types.tcx;
    let owner = tcx.parent(assoc);
    if !tcx.is_diagnostic_item(rustc_span::sym::From, tr)
        || !owner.is_local()
        || !types.encodes_trait_type_parameters(owner)
        || !tcx.generics_of(assoc).own_params.is_empty()
    {
        return None;
    }
    let ty::Alias(_, alias) = site.type_at(0).kind() else {
        return None;
    };
    let source = site.type_at(1);
    if alias.kind != (ty::AliasTyKind::Projection { def_id: assoc })
        || !matches!(source.kind(), ty::Param(_))
    {
        return None;
    }
    let identity = ty::GenericArgs::identity_for_item(tcx, assoc);
    let mut sources = tcx
        .explicit_item_bounds(assoc)
        .iter_instantiated_copied(tcx, identity)
        .filter_map(|clause| {
            let bound = clause.skip_norm_wip().0.as_trait_clause()?.skip_binder();
            if bound.def_id() != tr {
                return None;
            }
            let ty::Param(formal) = bound.trait_ref.args.type_at(1).kind() else {
                return None;
            };
            (formal.index != 0 && alias.args.type_at(formal.index as usize) == source)
                .then(|| type_param_name(formal.name, formal.index))
        });
    sources.next().filter(|_| sources.next().is_none())
}

#[derive(Clone)]
pub enum Witness {
    // A private trait with finitely many concrete implementations can
    // dispatch an operation that needs a caller-specific object witness.
    ImplOrdinal(Vec<DefId>),
    Named(String),
    // A direct generic receiver can share the continuation and the array
    // field implementations of an associated receiver.
    Slice,
    // For a trait method returning an exclusive map field, the witness
    // exchanges that field with the caller's temporary. Keys are impl ids.
    MapExchange(std::collections::HashMap<DefId, String>),
}

// A Blood trait cannot declare associated types or generic operations. Pass the
// associated types as trait parameters and declare only the operations used,
// with the method arguments fixed by the call site.
#[derive(Clone)]
pub struct Operation<'tcx> {
    pub owner: DefId,
    pub method: DefId,
    pub name: String,
    pub declaration: String,
    pub result: String,
    pub arg_count: usize,
    pub fallible: bool,
    // The error is a generic/projection value: implementations unwrap the
    // concrete fail-channel payload instead of forwarding the wrapper.
    pub error_value: bool,
    pub constant: bool,
    // The associated type and the Rust arguments of the projected operation.
    pub projection: Option<(DefId, ty::GenericArgsRef<'tcx>)>,
    // Method-level type parameters fixed by the use site, keyed by their
    // trait-method parameter name. Witness generation uses these only when
    // the instantiation is concrete enough to render inside the impl.
    pub method_types: Vec<(String, Ty<'tcx>)>,
    // Witness trait override for operations whose correct encoding is not
    // the trait's default witness family (notably slice-target AsRef).
    pub witness: Option<Witness>,
    // Mutable inputs passed as mutable byte slices because their
    // associated Rust type is a fixed MaybeUninit<u8> array.
    pub byte_buffer_args: Vec<(usize, DefId)>,
    // Projection path and root parameter needed by this operation signature.
    pub nested_witness: Option<crate::program::NestedWitness>,
}

fn self_type_token(ty: &str) -> bool {
    let mut start = 0;
    let bytes = ty.as_bytes();
    for i in 0..=bytes.len() {
        let part = i < bytes.len() && (bytes[i].is_ascii_alphanumeric() || bytes[i] == b'_');
        if part {
            continue;
        }
        if &ty[start..i] == "Self" {
            return true;
        }
        start = i + 1;
    }
    false
}

fn replace_self_type(ty: &str, replacement: &str) -> String {
    let mut out = String::new();
    let mut token = String::new();
    for c in ty.chars() {
        if c.is_ascii_alphanumeric() || c == '_' {
            token.push(c);
        } else {
            if token == "Self" {
                out.push_str(replacement);
            } else {
                out.push_str(&token);
            }
            token.clear();
            out.push(c);
        }
    }
    if token == "Self" {
        out.push_str(replacement);
    } else {
        out.push_str(&token);
    }
    out
}

pub(super) fn replace_type_token(ty: &str, token: &str, replacement: &str) -> String {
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

pub(super) fn snake_case(name: &str) -> String {
    let mut out = String::new();
    for (index, c) in name.chars().enumerate() {
        if c.is_ascii_uppercase() {
            if index != 0 {
                out.push('_');
            }
            out.push(c.to_ascii_lowercase());
        } else {
            out.push(c);
        }
    }
    out
}

fn nested_self_inner<'a>(ty: Ty<'a>, this: Ty<'a>) -> bool {
    match ty.kind() {
        ty::Param(param) => param.name == rustc_span::kw::SelfUpper,
        ty::Alias(_, alias) if matches!(alias.args.type_at(0).kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper) => {
            false
        }
        ty::Ref(_, inner, _) => nested_self_inner(*inner, this),
        ty::Slice(inner) => nested_self_inner(*inner, this),
        ty::Array(inner, _) => nested_self_inner(*inner, this),
        ty::Tuple(fields) => fields.iter().any(|field| nested_self_inner(field, this)),
        ty::Adt(_, args) => args.types().any(|field| nested_self_inner(field, this)),
        _ => false,
    }
}

fn nested_self<'a>(ty: Ty<'a>, this: Ty<'a>) -> bool {
    ty.peel_refs() != this && nested_self_inner(ty, this)
}

fn representable_method_ty<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    owner: DefId,
    implementor: Option<Ty<'tcx>>,
    projection_outer_type: Option<Ty<'tcx>>,
    projection_type: Option<Ty<'tcx>>,
    trait_args: &[Ty<'tcx>],
    ty: Ty<'tcx>,
    nested: bool,
    item_param: Option<Ty<'tcx>>,
) -> bool {
    let ty = ty.peel_refs();
    if item_param == Some(ty)
        || !ty.has_non_region_param()
        || (!nested && implementor.is_some_and(|implementor| ty == implementor))
        || projection_outer_type.is_some_and(|outer| ty == outer)
        || projection_type.is_some_and(|projection| ty == projection)
        || trait_args.iter().any(|trait_arg| ty == *trait_arg)
    {
        return true;
    }
    if let ty::Alias(_, alias) = ty.kind()
        && let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
        && trait_includes(tcx, owner, tcx.parent(assoc))
        && (implementor.is_some_and(|implementor| alias.args.type_at(0).peel_refs() == implementor)
            || matches!(alias.args.type_at(0).peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper))
    {
        return true;
    }
    let again = |inner| {
        representable_method_ty(
            tcx,
            owner,
            implementor,
            projection_outer_type,
            projection_type,
            trait_args,
            inner,
            true,
            item_param,
        )
    };
    match ty.kind() {
        ty::Array(inner, _) => again(*inner),
        ty::Slice(inner) => again(*inner),
        ty::Tuple(fields) => fields.iter().all(again),
        ty::Adt(_, args) => args.types().all(again),
        ty::Closure(_, parts) if tcx.is_lang_item(owner, crate::LangItem::Iterator) => {
            let sig = parts.as_closure().sig().skip_binder();
            let inputs: Vec<Ty<'tcx>> = if let [input] = sig.inputs()
                && let ty::Tuple(fields) = input.kind()
            {
                fields.iter().collect()
            } else {
                sig.inputs().to_vec()
            };
            inputs.into_iter().all(again) && again(sig.output())
        }
        _ => false,
    }
}

// Resolve the exact try_fold implementation rustc selects for an iterator.
// std forwards Iterator for &mut I to the pointee for sized iterators, so a
// reference layer is transparent only when the pointee itself uses the
// default. Unknown or genuinely overridden implementations are conservative
// rejections: all/any must not silently become a next loop.
pub(crate) fn iterator_try_fold_overridden<'tcx>(
    tcx: TyCtxt<'tcx>,
    env: ty::TypingEnv<'tcx>,
    owner: DefId,
    self_ty: Ty<'tcx>,
) -> bool {
    if matches!(self_ty.kind(), ty::Param(_)) {
        return false;
    }
    let Some(try_fold) = tcx
        .associated_items(owner)
        .in_definition_order()
        .find(|item| item.name().as_str() == "try_fold")
        .map(|item| item.def_id)
    else {
        return false;
    };
    iterator_method_overridden(tcx, env, try_fold, self_ty)
}

pub(crate) fn iterator_method_overridden<'tcx>(
    tcx: TyCtxt<'tcx>,
    env: ty::TypingEnv<'tcx>,
    method: DefId,
    self_ty: Ty<'tcx>,
) -> bool {
    let identity = ty::GenericArgs::identity_for_item(tcx, method);
    let args = tcx.mk_args_from_iter(identity.iter().enumerate().map(|(index, arg)| {
        if index == 0 { self_ty.into() } else { arg }
    }));
    let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, env, method, args) else {
        return true;
    };
    let target = instance.def_id();
    if target == method {
        return false;
    }
    let reference_forward = tcx.impl_of_assoc(target).is_some_and(|imp| {
        tcx.crate_name(imp.krate).as_str() == "core"
            && matches!(
                tcx.type_of(imp).instantiate_identity().skip_normalization().kind(),
                ty::Ref(_, inner, hir::Mutability::Mut)
                    if matches!(inner.kind(), ty::Param(_))
            )
    });
    if reference_forward && tcx.item_name(method).as_str() == "try_fold"
        && let ty::Ref(_, inner, hir::Mutability::Mut) = self_ty.kind()
    {
        return iterator_method_overridden(tcx, env, method, *inner);
    }
    true
}

// Resolve <T as Outer<I>>::Assoc: From<I> against the declaration of
// Outer. The source parameter can have another name and rustc index at
// each call, so neither belongs in the shared witness signature.
fn projection_from_parameter<'tcx>(
    types: &Types<'tcx>,
    owner: DefId,
    target: Ty<'tcx>,
    source: Ty<'tcx>,
) -> Option<String> {
    let tcx = types.tcx;
    let ty::Alias(_, alias) = target.kind() else {
        return None;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return None;
    };
    if tcx.parent(def_id) != owner
        || !tcx.generics_of(def_id).own_params.is_empty()
        || !types.encodes_trait_type_parameters(owner)
        || !matches!(source.kind(), ty::Param(_))
        || source == alias.args.type_at(0)
    {
        return None;
    }
    let identity = ty::GenericArgs::identity_for_item(tcx, def_id);
    let mut params = tcx
        .explicit_item_bounds(def_id)
        .iter_instantiated_copied(tcx, identity)
        .filter_map(|clause| {
            let bound = clause.skip_norm_wip().0.as_trait_clause()?.skip_binder();
            if !tcx.is_diagnostic_item(rustc_span::sym::From, bound.def_id())
                || !matches!(bound.self_ty().kind(),
                    ty::Alias(_, ty) if ty.kind == alias.kind && ty.args == identity)
            {
                return None;
            }
            let ty::Param(param) = *bound.trait_ref.args.type_at(1).kind() else {
                return None;
            };
            (param.index > 0 && alias.args.type_at(param.index as usize) == source)
                .then(|| type_param_name(param.name, param.index))
        });
    let name = params.next()?;
    params.next().is_none().then_some(name)
}

// The witness is shared by all uses of the outer trait. A caller-local
// equality on its iterator cannot justify returning Option<Self> there.
fn iterator_yields_owner<'tcx>(tcx: TyCtxt<'tcx>, iterator: Ty<'tcx>) -> bool {
    let ty::Alias(_, alias) = iterator.kind() else {
        return false;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return false;
    };
    tcx.explicit_item_bounds(def_id)
        .iter_instantiated_copied(tcx, alias.args)
        .any(|clause| {
            let Some(bound) = clause.skip_norm_wip().0.as_projection_clause() else {
                return false;
            };
            let bound = bound.skip_binder();
            tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, bound.def_id())
                && bound.term.as_type() == Some(alias.args.type_at(0))
                && matches!(bound.projection_term.self_ty().kind(),
                    ty::Alias(_, target) if target.kind == alias.kind && target.args == alias.args)
        })
}

pub(super) fn projected_into_iter(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    let ty::Alias(_, alias) = ty.kind() else {
        return false;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return false;
    };
    tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tcx.parent(def_id))
        && tcx.item_name(def_id).as_str() == "IntoIter"
        && matches!(alias.args.type_at(0).kind(), ty::Param(_))
}

fn iterator_related_trait(tcx: TyCtxt<'_>, owner: DefId) -> bool {
    tcx.lang_items()
        .iterator_trait()
        .is_some_and(|iterator| trait_includes(tcx, owner, iterator))
}

fn has_owner_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    implementor: Option<Ty<'tcx>>,
    ty: Ty<'tcx>,
) -> bool {
    ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
        let ty::Alias(_, alias) = part.peel_refs().kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return false;
        };
        if !trait_includes(tcx, owner, tcx.parent(assoc)) {
            return false;
        }
        let root = alias.args.type_at(0).peel_refs();
        implementor.is_some_and(|implementor| root == implementor)
            || matches!(root.kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
    })
}

fn owner_projection_inside_projection<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    implementor: Option<Ty<'tcx>>,
    ty: Ty<'tcx>,
) -> bool {
    ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
        let ty::Alias(_, outer) = part.peel_refs().kind() else {
            return false;
        };
        if !matches!(outer.kind, ty::AliasTyKind::Projection { .. }) {
            return false;
        }
        outer.args.type_at(0).walk().filter_map(|arg| arg.as_type()).any(|inner| {
            let ty::Alias(_, alias) = inner.peel_refs().kind() else {
                return false;
            };
            let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                return false;
            };
            if !trait_includes(tcx, owner, tcx.parent(assoc)) {
                return false;
            }
            let root = alias.args.type_at(0).peel_refs();
            implementor.is_some_and(|implementor| root == implementor)
                || matches!(root.kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
        })
    })
}

fn rebind_owner_projection_to_self<'tcx>(
    tcx: TyCtxt<'tcx>,
    owner: DefId,
    implementor: Option<Ty<'tcx>>,
    ty: Ty<'tcx>,
) -> Ty<'tcx> {
    let Some(implementor) = implementor else {
        return ty;
    };
    let mut folder = ty::BottomUpFolder {
        tcx,
        ty_op: |ty: Ty<'tcx>| {
            let ty::Alias(_, alias) = ty.kind() else {
                return ty;
            };
            let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                return ty;
            };
            let self_rooted = matches!(
                alias.args.type_at(0).peel_refs().kind(),
                ty::Param(param) if param.name == rustc_span::kw::SelfUpper
            );
            if !trait_includes(tcx, owner, tcx.parent(assoc))
                || (!self_rooted && alias.args.type_at(0).peel_refs() != implementor)
            {
                return ty;
            }
            let args = tcx.mk_args_from_iter(alias.args.iter().enumerate().map(|(index, arg)| {
                if index == 0 { tcx.types.self_param.into() } else { arg }
            }));
            Ty::new_projection_from_args(tcx, ty::IsRigid::No, assoc, args)
        },
        lt_op: |region| region,
        ct_op: |constant| constant,
    };
    ty.fold_with(&mut folder)
}

impl<'tcx> Lower<'_, 'tcx> {
    // A concrete caller can execute a verified copy-and-update default
    // directly. Resolve both methods so an override never runs the default
    // and a generic receiver still goes through its caller's witness.
    pub(super) fn concrete_copy_callback(
        &mut self,
        method: DefId,
        update: DefId,
        site: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        caller: Option<(hir::HirId, rustc_span::Span)>,
    ) -> Result<Option<String>, String> {
        let Some(&receiver) = args.first() else { return Ok(None) };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if site.has_non_region_param()
            || self.expr_local(receiver).is_none()
            || self.check.expr_ty(receiver) != site.type_at(0)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            || !self.tcx.type_is_copy_modulo_regions(env, site.type_at(0))
            || track_caller(self.tcx, method)
            || !matches!(ty::Instance::try_resolve(self.tcx, env, method, site),
                Ok(Some(selected)) if selected.def_id() == method)
        {
            return Ok(None);
        }
        let Ok(Some(implementation)) = ty::Instance::try_resolve(self.tcx, env, update, site)
            else { return Ok(None) };
        if !implementation.def_id().is_local() || track_caller(self.tcx, implementation.def_id()) {
            return Ok(None);
        }
        let copy = self.unique_local("baWorking".into());
        let first = self.expr(receiver)?;
        let target = self.call_key(implementation.def_id(), implementation.args)?;
        let call = self.invoke_instantiated(
            target, args, Some(&copy), Some(implementation.args), None, caller,
        )?;
        Ok(Some(block(&[format!("let {copy} = {first}"), call, copy])))
    }

    // Blood permits one impl per trait and receiver. Keep the Rhs argument
    // on a separate witness so same-type comparisons retain their ABI.
    pub(super) fn cross_projection_equality(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        op: &str,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        // PartialEq::ne can be overridden independently of eq.
        if op != "==" {
            return Ok(None);
        }
        let Some(method) = self.check.type_dependent_def_id(expr.hir_id) else {
            return Ok(None);
        };
        let Some(owner) = self.tcx.trait_of_assoc(method) else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(owner, crate::LangItem::PartialEq)
            || self.tcx.item_name(method).as_str() != "eq"
        {
            return Ok(None);
        }
        // Only the blanket impl for two shared references forwards to the
        // pointees. An unmatched reference is part of the selected impl.
        let mut lhs = self.check.expr_ty(left);
        let mut rhs = self.check.expr_ty(right);
        while let (
            ty::Ref(_, a, hir::Mutability::Not),
            ty::Ref(_, b, hir::Mutability::Not),
        ) = (*lhs.kind(), *rhs.kind())
        {
            lhs = a;
            rhs = b;
        }
        let ty::Alias(_, alias) = lhs.kind() else {
            return Ok(None);
        };
        if lhs == rhs
            || !matches!(alias.kind, ty::AliasTyKind::Projection { .. })
            || !matches!(alias.args.type_at(0).kind(), ty::Param(_))
        {
            return Ok(None);
        }
        let witness = self.tcx.mk_args(&[lhs.into(), rhs.into()]);
        let verified = self.tcx.param_env(self.id).caller_bounds().any(|clause| {
            clause.as_trait_clause().is_some_and(|bound| {
                let bound = bound.skip_binder();
                bound.def_id() == owner && bound.trait_ref.args == witness
            })
        });
        let shared_borrow = |operand: &'tcx Expr<'tcx>| {
            let adjustments = self.check.expr_adjustments(operand);
            adjustments.len() <= 1 && adjustments.iter().all(|adj| {
                matches!(adj.kind, Adjust::Borrow(_))
                    && matches!(adj.target.kind(), ty::Ref(_, _, hir::Mutability::Not))
            })
        };
        if !verified || !shared_borrow(left) || !shared_borrow(right) {
            return Ok(None);
        }
        let x = self.expr(left)?;
        let y = self.expr(right)?;
        self.method_witnesses.push((rustc_span::Symbol::intern("BaCrossPartialEq"), witness));
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaCrossPartialEq".into(),
            "pub trait BaCrossPartialEq<Rhs> {\n    fn eq(arg0: Self, arg1: Rhs) -> bool\n}".into(),
        );
        Ok(Some(format!("(BaCrossPartialEq.eq({x}, {y}))")))
    }

    pub(crate) fn slot_operation(&mut self, method: DefId, input: usize, value: String, result: String) {
        let name = self.tcx.item_name(method).to_string();
        self.operations.push(Operation {
            owner: self.tcx.parent(method),
            method,
            declaration: format!("fn {name}(arg0: Self, mut arg{input}: {value}) -> {result}"),
            name,
            result,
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
    }

    pub(crate) fn clone_witness(&mut self) -> Option<String> {
        let owner = self.tcx.lang_items().clone_trait()?;
        let method = self.tcx.lang_items().clone_fn()?;
        self.operations.push(Operation {
            owner,
            method,
            name: "clone_op".into(),
            declaration: "fn clone_op(arg0: Self) -> Self".into(),
            result: "Self".into(),
            arg_count: 1,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        Some(trait_name(self.tcx, owner))
    }

    pub(super) fn clone_from_method(&self) -> Option<DefId> {
        let owner = self.tcx.lang_items().clone_trait()?;
        self.tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "clone_from")
            .map(|item| item.def_id)
    }

    // Even Copy types may override clone_from. Keep the destination slot
    // and let the actual Clone implementation observe its previous value.
    pub(super) fn clone_from_witness(&mut self, element: Ty<'tcx>) -> Option<String> {
        let owner = self.tcx.lang_items().clone_trait()?;
        let method = self.clone_from_method()?;
        self.propagated_refs
            .borrow_mut()
            .push(ty::TraitRef::new(self.tcx, owner, [element]));
        self.operations.push(Operation {
            owner,
            method,
            name: "clone_from".into(),
            nested_witness: None,
            declaration: "fn clone_from(mut arg0: Self, arg1: Self) -> ()".into(),
            result: "()".into(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        // The default implementation calls clone, including for Fuse.
        self.clone_witness()
    }

    fn projection_operands(
        &self,
        owner: DefId,
        implementor: Option<Ty<'tcx>>,
        ty: Ty<'tcx>,
        replacements: &mut Vec<(String, String)>,
        nested: &mut Option<(NestedProjection, u32)>,
    ) -> bool {
        let tcx = self.tcx;
        let function = &self.program.functions[&self.key];
        if !ty.has_non_region_param() {
            return true;
        }
        if let Some((path, index)) = NestedProjection::from_type(ty)
            && path.root(tcx) == owner
            && function
                .traits
                .contains(&(path.prefix.map_or(owner, |item| tcx.parent(item)), index))
            && let Some((_, caller)) = function.nested_projections.get(&ty)
        {
            if nested.is_some_and(|other| other != (path, index)) {
                return false;
            }
            *nested = Some((path, index));
            if !replacements.iter().any(|(from, _)| from == caller) {
                replacements.push((caller.clone(), path.parameter(tcx)));
            }
            return true;
        }
        // The first associated type of a projected implementor already
        // has its own parameter in the caller.
        if let Some((_, caller)) = function.nested_projections.get(&ty)
            && let ty::Alias(_, alias) = ty.kind()
            && let ty::AliasTyKind::Projection { def_id } = alias.kind
            && tcx.parent(def_id) == owner
            && Some(alias.args.type_at(0)) == implementor
        {
            if !replacements.iter().any(|(from, _)| from == caller) {
                replacements.push((caller.clone(), projection_name(tcx, "Self", def_id)));
            }
            return true;
        }
        let mut exact = function.projection_terms.iter().filter(|(name, term)| {
            **term == ty
                && function
                    .projection_sources
                    .get(*name)
                    .is_some_and(|(trait_owner, _, _)| *trait_owner == owner)
        });
        if let Some((caller, _)) = exact.next() {
            if exact.next().is_some() {
                return false;
            }
            let Some(rendered) = function.projection_types.get(caller) else {
                return false;
            };
            let declaration = projection_name(tcx, "Self", function.projection_sources[caller].2);
            if !replacements.iter().any(|(from, _)| from == rendered) {
                replacements.push((rendered.clone(), declaration));
            }
            return true;
        }
        match ty.kind() {
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && trait_includes(tcx, owner, tcx.parent(assoc))
                    && let ty::Param(param) = alias.args.type_at(0).kind()
                    && function.traits.contains(&(owner, param.index)) =>
            {
                let caller =
                    projection_name(tcx, projection_owner_name(param.name, param.index), assoc);
                if !function.projections.contains(&caller)
                    && !function.projection_types.contains_key(&caller)
                {
                    return false;
                }
                let declaration = projection_name(tcx, "Self", assoc);
                if !replacements.iter().any(|(from, _)| *from == caller) {
                    replacements.push((caller, declaration));
                }
                true
            }
            ty::Array(inner, _) | ty::Slice(inner) => {
                self.projection_operands(owner, implementor, *inner, replacements, nested)
            }
            // A shared slice lowers to a view. Mapping its element projection
            // does not require copying the referent into the operation.
            ty::Ref(_, inner, hir::Mutability::Not)
                if inner.is_slice() || self.program.types.is_copy(*inner) =>
            {
                self.projection_operands(owner, implementor, *inner, replacements, nested)
            }
            ty::Param(param) if function.traits.contains(&(owner, param.index)) => {
                let caller = if param.name == rustc_span::kw::SelfUpper {
                    "BaSelf".into()
                } else {
                    type_param_name(param.name, param.index)
                };
                if !replacements.iter().any(|(from, _)| *from == caller) {
                    replacements.push((caller, "Self".into()));
                }
                true
            }
            ty::Param(param) => {
                let mut found = None;
                for clause in tcx.param_env(self.id).caller_bounds() {
                    let Some(bound) = clause.as_projection_clause() else {
                        continue;
                    };
                    let bound = bound.skip_binder();
                    if bound.term.as_type().is_none_or(|term| term != ty) {
                        continue;
                    }
                    let ty::Param(implementation) = bound.projection_term.self_ty().kind() else {
                        continue;
                    };
                    if !trait_includes(tcx, owner, tcx.parent(bound.def_id()))
                        || !function.traits.contains(&(owner, implementation.index))
                    {
                        continue;
                    }
                    found = Some((
                        projection_name(
                            tcx,
                            projection_owner_name(implementation.name, implementation.index),
                            bound.def_id(),
                        ),
                        projection_name(tcx, "Self", bound.def_id()),
                    ));
                    break;
                }
                if found.is_none()
                    && let Some((path, index, middle)) = NestedProjection::from_bounds(tcx, self.id, ty)
                    && path.root(tcx) == owner
                    && function.traits.contains(&(owner, index))
                {
                    if nested.is_some_and(|other| other != (path, index)) {
                        return false;
                    }
                    *nested = Some((path, index));
                    let from = if function.projection_equalized_params.contains(&param.index) {
                        projection_name(tcx, projection_owner_name(middle.name, middle.index), path.second())
                    } else {
                        type_param_name(param.name, param.index)
                    };
                    if !replacements.iter().any(|(old, _)| *old == from) {
                        replacements.push((from, path.parameter(tcx)));
                    }
                    return true;
                }
                let Some((from, to)) = found else {
                    return false;
                };
                // Rename whichever of the two equal names the caller prints.
                let from = if function.projection_equalized_params.contains(&param.index) {
                    from
                } else {
                    type_param_name(param.name, param.index)
                };
                if !replacements.iter().any(|(old, _)| *old == from) {
                    replacements.push((from, to));
                }
                true
            }
            ty::Tuple(fields) => fields.iter().all(|field| {
                self.projection_operands(owner, implementor, field, replacements, nested)
            }),
            ty::Adt(_, args) => args.types().all(|field| {
                self.projection_operands(owner, implementor, field, replacements, nested)
            }),
            _ => false,
        }
    }

    // Operation signatures live inside the witness trait, where an associated
    // type is named after Self. A caller writes the same projection after its
    // own type parameter. Translate the type in the caller scope first, then
    // rebind every projection token to the witness declaration scope. Type
    // parameters not represented by such a projection remain method-generic
    // and therefore cannot appear in a Blood trait operation.
    fn projected_operation_type(
        &self,
        owner: DefId,
        implementor: Option<Ty<'tcx>>,
        ty: Ty<'tcx>,
        symbolic_associations: bool,
        nested: &mut Option<(NestedProjection, u32)>,
    ) -> Code {
        let rebound = if symbolic_associations {
            rebind_owner_projection_to_self(self.tcx, owner, implementor, ty)
        } else {
            ty
        };
        let has_self_projection = rebound
            .walk()
            .filter_map(|arg| arg.as_type())
            .any(|part| {
                let ty::Alias(_, alias) = part.peel_refs().kind() else {
                    return false;
                };
                let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                    return false;
                };
                trait_includes(self.tcx, owner, self.tcx.parent(assoc))
                    && matches!(
                        alias.args.type_at(0).peel_refs().kind(),
                        ty::Param(param) if param.name == rustc_span::kw::SelfUpper
                    )
            });
        let owner_is_into_iterator =
            self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner);
        if symbolic_associations
            && (iterator_related_trait(self.tcx, owner) || owner_is_into_iterator)
            && has_self_projection
            && let Ok(mapped) = self
                .program
                .types
                .in_trait(owner, |types| types.signature_type(rebound))
        {
            return Ok(mapped);
        }
        let mut replacements = Vec::new();
        if !self.projection_operands(owner, implementor, ty, &mut replacements, nested)
            || replacements.is_empty()
        {
            return Err("generic trait operation".into());
        }
        let mut declarations = std::collections::HashSet::new();
        if !replacements
            .iter()
            .all(|(_, to)| declarations.insert(to.clone()))
        {
            return Err("generic trait operation".into());
        }
        let mut mapped = self.program.types.signature_type(ty)?;
        replacements.sort_by_key(|(from, _)| std::cmp::Reverse(from.len()));
        for (from, to) in replacements {
            mapped = if from.chars().all(|c| c.is_ascii_alphanumeric() || c == '_') {
                replace_type_token(&mapped, &from, &to)
            } else {
                mapped.replace(&from, &to)
            };
        }
        Ok(mapped)
    }

    fn closure_operation_type(
        &self,
        tr: DefId,
        owner: DefId,
        implementor: Option<Ty<'tcx>>,
        projection_outer_type: Option<Ty<'tcx>>,
        projection_type: Option<Ty<'tcx>>,
        projection_parameter: Option<&str>,
        ty: Ty<'tcx>,
        nested: &mut Option<(NestedProjection, u32)>,
    ) -> Option<String> {
        let tcx = self.tcx;
        let ty::Closure(_, parts) = ty.peel_refs().kind() else {
            return None;
        };
        let sig = parts.as_closure().sig().skip_binder();
        let mut render = |part: Ty<'tcx>| -> Option<String> {
            let direct_projection = if let ty::Alias(_, alias) = part.peel_refs().kind()
                && let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                && trait_includes(tcx, owner, tcx.parent(assoc))
                && (implementor
                    .is_some_and(|implementor| alias.args.type_at(0).peel_refs() == implementor)
                    || matches!(alias.args.type_at(0).peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper))
            {
                Some(projection_name(tcx, "Self", assoc))
            } else {
                None
            };
            if let Some(projection) = direct_projection {
                Some(projection)
            } else if projection_outer_type.is_some_and(|outer| part.peel_refs() == outer)
                || implementor.is_some_and(|implementor| part.peel_refs() == implementor)
                || matches!(part.peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
            {
                Some("Self".into())
            } else if projection_type.is_some_and(|projection| part.peel_refs() == projection) {
                projection_parameter.map(str::to_owned)
            } else if part.has_non_region_param() {
                self.projected_operation_type(owner, implementor, part, true, nested)
                    .ok()
            } else {
                self.program
                    .types
                    .in_trait(tr, |types| types.signature_type(part))
                    .ok()
            }
        };
        let sig_inputs: Vec<Ty<'tcx>> = if let [input] = sig.inputs()
            && let ty::Tuple(fields) = input.kind()
        {
            fields.iter().collect()
        } else {
            sig.inputs().to_vec()
        };
        let mut inputs = Vec::new();
        for input in sig_inputs {
            let mode = if input.is_ref() || self.copied_capture.is_some() { "" } else { "move " };
            inputs.push(format!("{mode}{}", render(input)?));
        }
        let output = render(sig.output())?;
        Some(format!("({}) -> {output}", inputs.join(", ")))
    }

    fn nested_implementor_operation_type(
        &self,
        owner: DefId,
        ty: Ty<'tcx>,
        implementor: Ty<'tcx>,
    ) -> Code {
        let mapped = self
            .program
            .types
            .in_trait(owner, |types| types.signature_type(ty))?;
        let implementor = self.program.types.signature_type(implementor)?;
        Ok(replace_type_token(&mapped, &implementor, "Self"))
    }

    fn nested_implementor(&self, ty: Ty<'tcx>, implementor: Option<Ty<'tcx>>) -> bool {
        fn visit<'tcx>(ty: Ty<'tcx>, implementor: Ty<'tcx>) -> bool {
            if ty.peel_refs() == implementor {
                return true;
            }
            match ty.kind() {
                ty::Param(_) | ty::Alias(..) => false,
                ty::Ref(_, inner, _) => visit(*inner, implementor),
                ty::Slice(inner) => visit(*inner, implementor),
                ty::Array(inner, _) => visit(*inner, implementor),
                ty::Tuple(fields) => fields.iter().any(|field| visit(field, implementor)),
                ty::Adt(_, args) => args.types().any(|field| visit(field, implementor)),
                _ => false,
            }
        }
        let Some(implementor) = implementor else {
            return false;
        };
        matches!(implementor.kind(), ty::Param(_))
            && ty.peel_refs() != implementor
            && visit(ty, implementor)
    }

    pub(super) fn bound_trait(&self, method: DefId, receiver: Ty<'tcx>) -> Option<DefId> {
        let tr = self.tcx.trait_of_assoc(method)?;
        let ty::Param(param) = receiver.peel_refs().kind() else {
            return None;
        };
        self.program.functions[&self.key]
            .traits
            .contains(&(tr, param.index))
            .then_some(tr)
    }

    pub(super) fn projected_receiver(&self, receiver: Ty<'tcx>) -> bool {
        let ty::Alias(_, alias) = receiver.peel_refs().kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
            return false;
        };
        let ty::Param(param) = alias.args.type_at(0).kind() else {
            return false;
        };
        let outer = self.tcx.parent(assoc);
        self.tcx.def_kind(outer) == hir::def::DefKind::Trait
            && self.program.functions[&self.key]
                .traits
                .contains(&(outer, param.index))
    }

    // A projection that survived normalization as a distinct Blood
    // parameter can carry its own witnesses, independently of its owner.
    pub(super) fn named_projection(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Alias(_, alias) if alias.args.len() == 1)
            && self.projected_receiver(ty)
            && self.ty(ty).is_ok_and(|name| {
                self.program.functions[&self.key].projections.contains(&name)
            })
    }

    // Blood traits have no associated constants. Represent a constant used
    // through a bounded type parameter as a zero-argument trait operation,
    // passing the implementing type explicitly at the call site.
    pub(super) fn constant_operation(&mut self, id: DefId, args: ty::GenericArgsRef<'tcx>) -> Code {
        let tcx = self.tcx;
        let const_trait = tcx
            .trait_of_assoc(id)
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let self_ty = args
            .iter()
            .find_map(|arg| arg.as_type())
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let function = &self.program.functions[&self.key];
        let type_param = |param: ty::ParamTy| type_param_name(param.name, param.index);
        if let Some(code) = self.pixel_alpha_flag(id, self_ty) {
            return code;
        }
        let raw_ty = tcx.type_of(id).instantiate(tcx, args).skip_normalization();
        if crate::types::contains_opaque_trait_return(tcx, self_ty)
            || crate::types::contains_opaque_trait_return(tcx, raw_ty)
        {
            return Err("opaque trait method return".into());
        }
        if self.component_ops.is_some() {
            return self.component_arg(id, self_ty, ComponentKind::Constant);
        }
        let implementor_index = match self_ty.kind() {
            ty::Param(param) => Some(param.index),
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { .. } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                Some(param.index)
            }
            _ => None,
        };
        let (owner, projection, implementor) = match self_ty.kind() {
            ty::Param(param) => {
                if !function.traits.contains(&(const_trait, param.index)) {
                    return Err(format!("generic constant {}", tcx.def_path_str(id)));
                }
                (const_trait, None, type_param(*param))
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && let ty::Param(param) = alias.args.type_at(0).kind() =>
            {
                let owner = tcx.parent(assoc);
                if tcx.def_kind(owner) != hir::def::DefKind::Trait
                    || !function.traits.contains(&(owner, param.index))
                {
                    return Err(format!("generic constant {}", tcx.def_path_str(id)));
                }
                let projection =
                    projection_name(tcx, projection_owner_name(param.name, param.index), assoc);
                if !function.projections.contains(&projection) {
                    return Err(format!("generic constant {}", tcx.def_path_str(id)));
                }
                (owner, Some(assoc), type_param(*param))
            }
            ty::Alias(..)
                if let Some((Some(owner), name)) = function.nested_projections.get(&self_ty)
                    && *owner == const_trait
                    && ((args.len() == 1 && raw_ty == self_ty)
                        || (args.len() == 2 && raw_ty.is_integral()
                            && args[1].as_type().is_some_and(|argument|
                                crate::program::linked_projection::output(tcx, const_trait, self_ty, argument).is_some()))) =>
            {
                (const_trait, None, name.clone())
            }
            _ => return Err(format!("generic constant {}", tcx.def_path_str(id))),
        };
        let output = match raw_ty.kind() {
            ty::Alias(..) if projection.is_none() && raw_ty == self_ty => "Self".into(),
            ty::Param(param)
                if param.name == rustc_span::kw::SelfUpper
                    || Some(param.index) == implementor_index =>
            {
                if let Some(assoc) = projection {
                    projection_name(tcx, "Self", assoc)
                } else {
                    "Self".into()
                }
            }
            ty::Alias(_, alias)
                if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                    && trait_includes(tcx, owner, tcx.parent(assoc)) =>
            {
                projection_name(tcx, "Self", assoc)
            }
            ty::Param(_) => return Err(format!("generic constant type {}", raw_ty)),
            _ => self
                .program
                .types
                .in_trait(owner, |types| types.signature_type(raw_ty))?,
        };
        let constant = tcx.item_name(id).to_string();
        let name = if let Some(assoc) = projection {
            format!("{}_{constant}", snake_case(tcx.item_name(assoc).as_str()))
        } else {
            constant
        };
        self.operations.push(Operation {
            owner,
            method: id,
            name: name.clone(),
            declaration: format!("fn {name}() -> {output}"),
            result: output,
            arg_count: 0,
            fallible: false,
            error_value: false,
            constant: true,
            projection: projection.map(|assoc| (assoc, args)),
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        let owner = trait_name(tcx, owner);
        Ok(format!("{owner}.{name}<{implementor}>()"))
    }

    pub(super) fn register_into_iter_witness_operation(&mut self) -> Option<(rustc_span::def_id::DefId, String)> {
        let owner = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)?;
        if let Some(into_iter_method) = self
            .tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "into_iter")
            && !self.operations.iter().any(|operation| {
                operation.owner == owner && operation.name == "into_iter"
            })
        {
            self.operations.push(Operation {
                owner,
                method: into_iter_method.def_id,
                name: "into_iter".into(),
                declaration: "fn into_iter(move arg0: Self) -> Self_IntoIter".into(),
                result: "Self_IntoIter".into(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                witness: None,
                nested_witness: None,
                byte_buffer_args: Vec::new(),
            });
        }
        Some((owner, trait_name(self.tcx, owner)))
    }

    // These std iterator constructors are structural. They do not depend on
    // the inner iterator implementation, unlike the other trait operations.
    // Structural std iterator constructors. Zip additionally requires proof
    // of the default dispatch and layout on the concrete cursors.
    fn iterator_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let output = crate::types::reveal_local_iterators_deep(
            self.tcx,
            self.check.expr_ty(e).peel_refs(),
            0,
        );
        let adaptor = crate::types::std_iter_adaptor(self.tcx, output)?;
        if matches!(adaptor, "cycle" | "fuse" | "enumerate" | "peekable" | "cloned") != args.is_empty()
            || matches!(adaptor, "chain" | "skip" | "take" | "zip") != (args.len() == 1)
        {
            return None;
        }
        let rendered = self.ty(output).ok()?;
        // With two projected IntoIter types, zip converts its right operand
        // exactly like chain. Track the left source through generic callers.
        let projected_zip = adaptor == "zip"
            && projected_into_iter(self.tcx, self.check.expr_ty(receiver))
            && matches!(self.check.expr_ty(&args[0]).kind(), ty::Param(_));
        let converted_input = if adaptor == "chain" || projected_zip {
            let other = &args[0];
            let other_ty = self.check.expr_ty(other).peel_refs();
            let ty::Param(param) = other_ty.kind() else {
                return None;
            };
            let owner = self.tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)?;
            let into_iter_assoc = self
                .tcx
                .associated_items(owner)
                .in_definition_order()
                .find(|item| item.name().as_str() == "IntoIter")?;
            let projected = Ty::new_projection(
                self.tcx,
                ty::IsRigid::Yes,
                into_iter_assoc.def_id,
                [other_ty],
            );
            let ty::Adt(_, output_args) = output.kind() else {
                return None;
            };
            if output_args.len() != 2
                || self.tcx.erase_and_anonymize_regions(output_args.type_at(1))
                    != self.tcx.erase_and_anonymize_regions(projected)
            {
                return None;
            }
            if projected_zip {
                let E::MethodCall(_, source, [], _) = receiver.kind else {
                    return None;
                };
                let conversion = self.check.type_dependent_def_id(receiver.hir_id)?;
                let ty::Param(left) = self.check.expr_ty(source).kind() else {
                    return None;
                };
                if self.tcx.trait_of_assoc(conversion) != Some(owner)
                    || self.tcx.item_name(conversion).as_str() != "into_iter"
                    || !self.check.expr_adjustments(source).is_empty()
                    || !self.check.expr_adjustments(receiver).is_empty()
                    || !self.check.expr_adjustments(other).is_empty()
                    || output_args.type_at(0) != self.check.expr_ty(receiver)
                {
                    return None;
                }
                let method = self.check.type_dependent_def_id(e.hir_id)?;
                self.default_reductions.insert((method, left.index));
                self.default_reductions.insert((conversion, param.index));
            }
            let other_value = self.direct_value(other).ok()?;
            let other_value = if matches!(other.kind, E::Path(_) | E::Field(..))
                && !self.program.types.is_copy(other_ty)
            {
                format!("move {other_value}")
            } else {
                other_value
            };
            let implementor = type_param_name(param.name, param.index);
            let owner_name = trait_name(self.tcx, owner);
            Some(format!(
                "{owner_name}.into_iter<{implementor}>({other_value})"
            ))
        } else {
            None
        };
        let zip_input = if adaptor == "zip" && !projected_zip {
            let other = &args[0];
            if !self.check.expr_adjustments(receiver).is_empty()
                || !self.check.expr_adjustments(other).is_empty()
            {
                return None;
            }
            let other_ty = crate::types::reveal_local_iterators_deep(
                self.tcx,
                self.check.expr_ty(other),
                0,
            );
            let ty::Adt(_, output_args) = output.kind() else {
                return None;
            };
            if output_args.len() != 2 {
                return None;
            }
            let right = crate::types::reveal_local_iterators_deep(self.tcx, output_args.type_at(1), 0);
            let left_input = crate::types::reveal_local_iterators_deep(
                self.tcx,
                self.check.expr_ty(receiver),
                0,
            );
            // Even an override that panics has the standard Zip return type.
            let method = self.check.type_dependent_def_id(e.hir_id)?;
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if output_args.type_at(0) != left_input
                || iterator_method_overridden(self.tcx, env, method, left_input)
            {
                return None;
            }
            // Iterators use the identity IntoIterator impl. An owned Vec
            // instead enters vec::IntoIter inside Zip; the translator already
            // represents that cursor as its backing Vec, so moving the same
            // value is the exact construction state.
            let vec_backed = self.program.types.vec_into_iter_item(right).is_some_and(|item| {
                matches!(other_ty.kind(), ty::Adt(def, args)
                    if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(args)
                        && args.type_at(0) == item)
            });
            if right != other_ty && !vec_backed {
                return None;
            }
            // The random-access specialization changes both construction and
            // pulling. These core types have no TrustedRandomAccess impl in
            // core; because the trait and implementor are both upstream, the
            // orphan rules make a downstream impl impossible. Their Zip therefore
            // uses the default state (index/len unused) and default next.
            let definite_default = |part: Ty<'tcx>| {
                if matches!(
                    crate::types::std_iter_adaptor(self.tcx, part),
                    Some("chain" | "cycle" | "rev" | "take")
                ) {
                    return true;
                }
                part.ty_adt_def().is_some_and(|def| {
                    Some(def.did()) == crate::types::str_chars_def(self.tcx)
                })
            };
            let left = crate::types::reveal_local_iterators_deep(
                self.tcx,
                output_args.type_at(0),
                0,
            );
            if !definite_default(left) && !definite_default(right) {
                return None;
            }
            let other_value = self.direct_value(other).ok()?;
            let other_value = if matches!(other.kind, E::Path(_) | E::Field(..))
                && !self.program.types.is_copy(other_ty)
            {
                format!("move {other_value}")
            } else {
                other_value
            };
            Some(other_value)
        } else {
            None
        };
        let input = self.check.expr_ty(receiver).peel_refs();
        let chars_value = if adaptor == "zip" {
            self.direct_chars_receiver(receiver).and_then(|text_expr| {
                let input = self.expr(text_expr).ok()?;
                Some(format!("(({input})[0..].clone(), 0u64)"))
            })
        } else {
            None
        };
        let value = if let Some(chars_value) = chars_value {
            chars_value
        } else {
            self.direct_value(receiver).ok()?
        };
        let value = if matches!(receiver.kind, E::Path(_) | E::Field(..))
            && !self.program.types.is_copy(input)
        {
            format!("move {value}")
        } else {
            value
        };
        if adaptor == "cycle" {
            if !matches!(receiver.kind, E::Path(_) | E::Field(..)) {
                return None;
            }
            let held = self.unique_local(format!("baCycleInput{}", e.hir_id.local_id.as_u32()));
            let original =
                self.unique_local(format!("baCycleOriginal{}", e.hir_id.local_id.as_u32()));
            let input_rendered = self.ty(input).ok()?;
            let clone_trait = self.clone_witness()?;
            return Some(Ok(format!(
                "{{ let {held}: {input_rendered} = {value}; let {original} = {clone_trait}.clone_op({held}); {rendered} {{ orig: {original}, iter: move {held} }} }}"
            )));
        }
        let body = match adaptor {
            "chain" => {
                let other = converted_input?;
                format!("a: .Some({value}), b: .Some({other})")
            }
            "zip" => {
                let other = zip_input.or(converted_input)?;
                format!("a: {value}, b: {other}, index: 0, len: 0")
            }
            "cloned" => format!("it: {value}"),
            "fuse" => format!("iter: .Some({value})"),
            "peekable" => format!("iter: {value}, peeked: .None"),
            "enumerate" => format!("iter: {value}, count: 0"),
            "skip" | "take" => {
                let limit = self.direct_value(&args[0]).ok()?;
                format!("iter: {value}, n: {limit}")
            }
            _ => return None,
        };
        Some(Ok(format!("{rendered} {{ {body} }}")))
    }

    pub(super) fn double_ended_trait(&self) -> Option<DefId> {
        self.tcx
            .get_diagnostic_item(rustc_span::Symbol::intern("DoubleEndedIterator"))
            .or_else(|| {
                self.tcx.param_env(self.id).caller_bounds().find_map(|clause| {
                    let bound = clause.as_trait_clause()?.no_bound_vars()?;
                    (bound.polarity == ty::ClausePolarity::Positive
                        && self.tcx.crate_name(bound.def_id().krate).as_str() == "core"
                        && self.tcx.item_name(bound.def_id()).as_str() == "DoubleEndedIterator")
                    .then_some(bound.def_id())
                })
            })
    }

    // Rev swaps the two primitive steps, preserving the inner size hint.
    // Consuming methods may dispatch to different overrides.
    fn rev_iterator_operation(
        &mut self,
        tr: DefId,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let tcx = self.tcx;
        let iterator = tcx.lang_items().iterator_trait()?;
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if !args.is_empty()
            || !matches!(receiver.kind, E::Path(_) | E::Field(..))
            || crate::types::std_iter_adaptor(tcx, receiver_ty) != Some("rev")
        {
            return None;
        }
        let ty::Adt(_, rev_args) = receiver_ty.kind() else {
            return None;
        };
        // Only a type parameter carries the required witness in the signature.
        let inner = rev_args.type_at(0);
        if !matches!(inner.kind(), ty::Param(_)) {
            return None;
        }
        let (owner, name) = match tcx.item_name(method).as_str() {
            "next" if tr == iterator => (self.double_ended_trait()?, "next_back"),
            "next_back" if Some(tr) == self.double_ended_trait() => (iterator, "next"),
            "size_hint" if tr == iterator => (iterator, "size_hint"),
            _ => return None,
        };
        let operation = tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.is_fn() && item.name().as_str() == name)?;
        let place = self.direct_value(receiver).ok()?;
        self.propagated_refs.borrow_mut().push(ty::TraitRef::new(tcx, iterator, [inner]));
        if owner != iterator {
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(tcx, owner, [inner]));
        }
        self.iterator_primitive(owner, operation.def_id, name);
        let access = if name == "size_hint" { "" } else { "mut " };
        let owner_name = trait_name(tcx, owner);
        Some(Ok(format!("{owner_name}.{name}({access}{place}.iter)")))
    }

    // `Peekable<I>` stores at most one remembered item. These operations are
    // reduced to that representation without exposing Rust's interior
    // reference from `peek`; the observer composition is handled separately.
    fn peekable_inner_has_iterator_witness(&self, tr: DefId, inner_raw_ty: Ty<'tcx>) -> bool {
        let inner_ty = inner_raw_ty.peel_refs();
        let base = if crate::types::is_std_iter_fuse(self.tcx, inner_ty) {
            let ty::Adt(_, args) = inner_ty.kind() else {
                return false;
            };
            args.type_at(0).peel_refs()
        } else {
            inner_ty
        };
        let ty::Param(param) = base.kind() else {
            return false;
        };
        self.program.functions[&self.key]
            .traits
            .contains(&(tr, param.index))
    }

    pub(super) fn iterator_primitive(&mut self, owner: DefId, method: DefId, name: &str) {
        let (access, result) = match name {
            "len" => ("", "u64"),
            "size_hint" => ("", "(u64, Option<u64>)"),
            "next" | "next_back" => ("mut ", "Option<Self_Item>"),
            _ => unreachable!(),
        };
        self.operations.push(Operation {
            owner,
            method,
            name: name.into(),
            declaration: format!("fn {name}({access}arg0: Self) -> {result}"),
            result: result.into(),
            arg_count: 1,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
    }

    fn peekable_next_call(
        &mut self,
        tr: DefId,
        method: DefId,
        owner_name: &str,
        place: &str,
        inner_raw_ty: Ty<'tcx>,
        serial: u32,
        result_ty: &str,
    ) -> Code {
        self.iterator_primitive(tr, method, "next");
        let inner_ty = inner_raw_ty.peel_refs();
        if let ty::Adt(_, args) = inner_ty.kind()
            && crate::types::is_std_iter_fuse(self.tcx, inner_ty)
        {
            self.require_default_fuse(args.type_at(0))?;
            let inner = self.unique_local(format!("baPeekFuseInner{serial}"));
            return Ok(self.fuse_poll(
                &format!("{place}.iter"),
                result_ty,
                serial,
                &inner,
                &format!("{owner_name}.next(mut {{value}})"),
            ));
        }
        Ok(format!("{owner_name}.next(mut {place}.iter)"))
    }

    fn peekable_size_hint_call(
        &mut self,
        tr: DefId,
        method: DefId,
        owner_name: &str,
        place: &str,
        inner_raw_ty: Ty<'tcx>,
        serial: u32,
    ) -> String {
        self.iterator_primitive(tr, method, "size_hint");
        let inner_ty = inner_raw_ty.peel_refs();
        if crate::types::is_std_iter_fuse(self.tcx, inner_ty) {
            let inner = self.unique_local(format!("baPeekFuseHint{serial}"));
            return format!(
                "match {place}.iter.iter {{ .None => (0u64, .Some(0u64)), .Some({inner}) => {owner_name}.size_hint({inner}) }}"
            );
        }
        format!("{owner_name}.size_hint({place}.iter)")
    }

    fn peekable_iterator_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let tcx = self.tcx;
        if !tcx.is_lang_item(tr, crate::LangItem::Iterator) || !args.is_empty() {
            return None;
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if !crate::types::is_std_iter_peekable(tcx, receiver_ty) {
            return None;
        }
        let ty::Adt(_, peekable_args) = receiver_ty.kind() else {
            return None;
        };
        let inner_raw_ty = peekable_args.type_at(0);
        if !matches!(receiver.kind, E::Path(_) | E::Field(..))
            || !self.peekable_inner_has_iterator_witness(tr, inner_raw_ty)
        {
            return None;
        }
        let owner_name = trait_name(tcx, tr);
        let method_name = tcx.item_name(method);
        let place = self.direct_value(receiver).ok()?;
        let serial = e.hir_id.local_id.as_u32();
        match method_name.as_str() {
            "next" => {
                let result_ty = self.ty(self.check.expr_ty(e)).ok()?;
                let call = match self.peekable_next_call(tr, method, &owner_name, &place, inner_raw_ty, serial, &result_ty) {
                    Ok(call) => call,
                    Err(reason) => return Some(Err(reason)),
                };
                let stored = self.unique_local(format!("baPeekStored{serial}"));
                Some(Ok(format!(
                    "match move {place}.peeked {{
    .Some({stored}) => {{
        {place}.peeked = .None
        {stored}
    }},
    .None => {{
        {place}.peeked = .None
        {call}
    }}
}}"
                )))
            }
            "size_hint" => {
                let call = self.peekable_size_hint_call(tr, method, &owner_name, &place, inner_raw_ty, serial);
                let low = self.unique_local(format!("baPeekLow{serial}"));
                let high = self.unique_local(format!("baPeekHigh{serial}"));
                let upper = self.unique_local(format!("baPeekUpper{serial}"));
                let shifted = format!(
                    "{{
        let ({low}, {high}): (u64, Option<u64>) = {call}
        (
            {low}.saturating_add(1u64),
            match {high} {{ .Some({upper}) => (try {upper}.checked_add(1u64)).ok(), .None => .None }},
        )
    }}"
                );
                Some(Ok(format!(
                    "match {place}.peeked {{
    .Some(.None) => (0u64, .Some(0u64)),
    .Some(.Some(_)) => {shifted},
    .None => {call},
}}"
                )))
            }
            _ => None,
        }
    }

    // Presence checks need no payload. An immediate Some binding observes
    // a bitwise copy, leaving the original in the cache even on rejection.
    pub(super) fn peekable_peek(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        observer: Option<(DefId, &str)>,
    ) -> Option<Code> {
        if !matches!(observer, None | Some((_, "is_some" | "is_none"))) {
            return None;
        }
        let E::MethodCall(_, peek_receiver, [], _) = receiver.kind else {
            return None;
        };
        let tcx = self.tcx;
        let peek = self.check.type_dependent_def_id(receiver.hir_id)?;
        let iterator = tcx.lang_items().iterator_trait()?;
        if peek.krate != iterator.krate
            || observer.is_some_and(|(id, _)| {
                id.krate != iterator.krate || tcx.trait_of_assoc(id).is_some()
            })
            || tcx.trait_of_assoc(peek).is_some()
            || tcx.item_name(peek).as_str() != "peek"
        {
            return None;
        }
        let peekable_ty = self.check.expr_ty(peek_receiver).peel_refs();
        if !crate::types::is_std_iter_peekable(tcx, peekable_ty) {
            return None;
        }
        let ty::Adt(_, peekable_args) = peekable_ty.kind() else {
            return None;
        };
        let inner_raw_ty = peekable_args.type_at(0);
        if !matches!(peek_receiver.kind, E::Path(_) | E::Field(..))
            || !self.peekable_inner_has_iterator_witness(iterator, inner_raw_ty)
        {
            return None;
        }
        let next = tcx
            .associated_items(iterator)
            .in_definition_order()
            .find(|item| item.name().as_str() == "next")?;
        let owner_name = trait_name(tcx, iterator);
        let place = self.direct_value(peek_receiver).ok()?;
        let serial = receiver.hir_id.local_id.as_u32();
        let item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
        let projected = crate::types::reduce_std_iter_adapter_item_projection(
            tcx,
            Ty::new_projection(tcx, ty::IsRigid::No, item, [inner_raw_ty]),
        );
        let result_ty = format!("Option<{}>", self.ty(projected).ok()?);
        let call = match self.peekable_next_call(iterator, next.def_id, &owner_name, &place, inner_raw_ty, serial, &result_ty) {
            Ok(call) => call,
            Err(reason) => return Some(Err(reason)),
        };
        let stored = self.unique_local(format!("baPeekStored{serial}"));
        let out = self.unique_local(format!("baPeekOut{serial}"));
        let Some((_, observer)) = observer else {
            let copy = self.copy_witness(projected).ok()?;
            let value = self.unique_local(format!("baPeekValue{serial}"));
            let snapshot = self.unique_local(format!("baPeekSnapshot{serial}"));
            return Some(Ok(format!(
                "{{
    let {out}: {result_ty} = match move {place}.peeked {{
        .Some({stored}) => {{ {place}.peeked = .None; {stored} }},
        .None => {{ {place}.peeked = .None; {call} }},
    }}
    match {out} {{
        .Some({value}) => {{
            let {snapshot} = {copy}.copy_value({value})
            {place}.peeked = .Some(.Some({value}))
            {result_ty}.Some({snapshot})
        }},
        .None => {{
            {place}.peeked = .Some(.None)
            {result_ty}.None
        }},
    }}
}}"
            )));
        };
        let present = self.unique_local(format!("baPeekPresent{serial}"));
        let answer = |value: &str| {
            if observer == "is_some" {
                value.to_owned()
            } else {
                format!("!{value}")
            }
        };
        Some(Ok(format!(
            "match move {place}.peeked {{
    .Some({stored}) => {{
        let {present} = {stored}.is_some()
        {place}.peeked = .Some({stored})
        {}
    }},
    .None => {{
        {place}.peeked = .None
        let {out} = {call}
        let {present} = {out}.is_some()
        {place}.peeked = .Some({out})
        {}
    }}
}}",
            answer(&present),
            answer(&present)
        )))
    }

    // std::iter::Fuse is represented structurally as `{ iter: Option<I> }`.
    // Forward observer/mutation operations with the exact take/reinsert
    // protocol: once the inner iterator returns None the option stays None,
    // while a Some result carries the advanced inner iterator back into the
    // fuse. This is a property of the std type, not of an arbitrary adaptor.
    // The specialized FuseImpl for FusedIterator keeps the cursor after
    // None. A subsequent poll can still panic or produce effects.
    pub(super) fn require_default_fuse(&mut self, inner: Ty<'tcx>) -> Result<(), String> {
        let marker = self.tcx.lang_items().get(crate::LangItem::FusedIterator)
            .ok_or("FusedIterator trait")?;
        if self.trait_bound_proven(marker, inner) {
            return Err("specialized Fuse polling".into());
        }
        if let ty::Param(param) = inner.kind() {
            self.default_reductions.insert((marker, param.index));
        } else if inner.has_non_region_param() {
            return Err("unresolved Fuse polling".into());
        }
        Ok(())
    }

    pub(super) fn fuse_poll(
        &mut self,
        place: &str,
        result_ty: &str,
        serial: u32,
        inner: &str,
        call: &str,
    ) -> String {
        let cur = self.unique_local(format!("baFuseCurrent{serial}"));
        let out = self.unique_local(format!("baFuseOut{serial}"));
        let call = call.replace("{value}", &cur);
        format!(
            "match move {place}.iter {{\n    .None => {{\n        {place}.iter = .None\n        {result_ty}.None\n    }},\n    .Some({inner}) => {{\n        let {cur} = {inner}\n        let {out} = {call}\n        {place}.iter = if {out}.is_some() {{ .Some({cur}) }} else {{ .None }}\n        {out}\n    }}\n}}"
        )
    }

    fn fuse_iterator_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let tcx = self.tcx;
        let iterator = tcx.lang_items().iterator_trait()?;
        if tr.krate != iterator.krate || !trait_includes(tcx, tr, iterator) {
            return None;
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if !crate::types::is_std_iter_fuse(tcx, receiver_ty) {
            return None;
        }
        let ty::Adt(_, fuse_args) = receiver_ty.kind() else {
            return None;
        };
        let inner_raw_ty = fuse_args.type_at(0);
        let inner_ty = inner_raw_ty.peel_refs();
        if !matches!(receiver.kind, E::Path(_) | E::Field(..)) {
            return None;
        }
        let owner_name = trait_name(tcx, tr);
        let method_name = tcx.item_name(method);
        if matches!(method_name.as_str(), "all" | "any") {
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            if iterator_try_fold_overridden(tcx, env, tr, inner_raw_ty) {
                return Some(Err("fused try_fold override".into()));
            }
        }
        if matches!(method_name.as_str(), "next" | "next_back" | "all" | "any")
            && let Err(reason) = self.require_default_fuse(inner_raw_ty)
        {
            return Some(Err(reason));
        }
        if matches!(method_name.as_str(), "all" | "any")
            && let [predicate] = args
        {
            let place = self.direct_value(receiver).ok()?;
            let serial = e.hir_id.local_id.as_u32();
            let inner = self.unique_local(format!("baFuseInner{serial}"));
            let cur = self.unique_local(format!("baFuseCurrent{serial}"));
            let item = self.unique_local(format!("baFuseItem{serial}"));
            let outcome = self.unique_local(format!("baFuseOutcome{serial}"));
            let mut setup = Vec::new();
            let test = self
                .iterator_callback(predicate, &[&item], &mut setup)
                .ok()?;
            if let Some(next) = tcx
                .associated_items(tr)
                .in_definition_order()
                .find(|item| item.name().as_str() == "next")
            {
                self.operations.push(Operation {
                    owner: tr,
                    method: next.def_id,
                    name: "next".into(),
                    declaration: "fn next(mut arg0: Self) -> Option<Self_Item>".into(),
                    result: "Option<Self_Item>".into(),
                    arg_count: 1,
                    fallible: false,
                    error_value: false,
                    constant: false,
                    projection: None,
                    method_types: Vec::new(),
                    nested_witness: None,
                    witness: None,
                    byte_buffer_args: Vec::new(),
                });
            }
            let all = method_name.as_str() == "all";
            let body = crate::program::fuse_reduction_loop(
                &owner_name,
                &place,
                &inner,
                &cur,
                &item,
                &outcome,
                &test,
                all,
            );
            let setup = if setup.is_empty() {
                String::new()
            } else {
                format!("{}
    ", setup.join("
    "))
            };
            return Some(Ok(format!("{{
    {setup}{body}
}}")));
        }
        if !args.is_empty() {
            return None;
        }
        match method_name.as_str() {
            "count" | "last" | "next" | "size_hint" if tr == iterator => {}
            "next_back" if tcx.item_name(tr).as_str() == "DoubleEndedIterator" => {}
            "len" if tcx.item_name(tr).as_str() == "ExactSizeIterator" => {}
            _ => return None,
        }
        let place = self.direct_value(receiver).ok()?;
        let result_ty = self.ty(self.check.expr_ty(e)).ok()?;
        let serial = e.hir_id.local_id.as_u32();
        let inner = self.unique_local(format!("baFuseInner{serial}"));
        let mut concrete = None;
        if let ty::Param(param) = inner_ty.kind() {
            if tr == iterator && !self.program.functions[&self.key]
                .traits
                .contains(&(tr, param.index))
            {
                return None;
            }
            // A poll must use the normalized Item even when the signature
            // already contains an Iterator bound with a synthetic Item.
            if tr != iterator || method_name.as_str() == "next" {
                self.propagated_refs
                    .borrow_mut()
                    .push(ty::TraitRef::new(tcx, tr, [inner_raw_ty]));
            }
        } else {
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let instance =
                ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[inner_raw_ty.into()]))
                    .ok()??;
            if !instance.def_id().is_local() {
                return None;
            }
            let key = self.call_key(instance.def_id(), instance.args).ok()?;
            let function = self.program.functions.get(&key)?;
            if function.todo.is_some()
                || function.params.len() != 1
                || function.error.is_some()
                || !function.effects.needs.is_empty()
                || !function.effects.fails.is_empty()
            {
                return None;
            }
            concrete = Some((
                key,
                function.name.clone(),
                function.effects.mutable.contains(&0),
            ));
        }
        match method_name.as_str() {
            "count" | "last" => {
                let is_count = method_name.as_str() == "count";
                let (declaration, result, none) = if is_count {
                    ("fn count(move arg0: Self) -> u64", "u64", "0u64")
                } else {
                    (
                        "fn last(move arg0: Self) -> Option<Self_Item>",
                        "Option<Self_Item>",
                        ".None",
                    )
                };
                let call = if let Some((key, name, mutable)) = &concrete {
                    if *mutable {
                        return None;
                    }
                    self.calls.push(Call {
                        target: *key,
                        handles_error: false,
                        origins: vec![None],
                    });
                    format!("{name}(move {{value}})")
                } else {
                    self.operations.push(Operation {
                        owner: tr,
                        method,
                        name: method_name.as_str().into(),
                        declaration: declaration.into(),
                        result: result.into(),
                        arg_count: 1,
                        fallible: false,
                        error_value: false,
                        constant: false,
                        projection: None,
                        method_types: Vec::new(),
                        nested_witness: None,
                        witness: None,
                        byte_buffer_args: Vec::new(),
                    });
                    format!("{owner_name}.{}(move {{value}})", method_name.as_str())
                };
                let call = call.replace("{value}", &inner);
                Some(Ok(format!(
                    "match move {place}.iter {{ .None => {none}, .Some({inner}) => {call} }}"
                )))
            }
            "next" | "next_back" => {
                let call = if let Some((key, name, mutable)) = &concrete {
                    if !mutable {
                        return None;
                    }
                    self.calls.push(Call {
                        target: *key,
                        handles_error: false,
                        origins: vec![None],
                    });
                    format!("{name}(mut {{value}})")
                } else {
                    self.operations.push(Operation {
                        owner: tr,
                        method,
                        name: method_name.as_str().into(),
                        declaration: format!("fn {method_name}(mut arg0: Self) -> Option<Self_Item>"),
                        result: "Option<Self_Item>".into(),
                        arg_count: 1,
                        fallible: false,
                        error_value: false,
                        constant: false,
                        projection: None,
                        method_types: Vec::new(),
                        nested_witness: None,
                        witness: None,
                        byte_buffer_args: Vec::new(),
                    });
                    format!("{owner_name}.{method_name}(mut {{value}})")
                };
                Some(Ok(self.fuse_poll(&place, &result_ty, serial, &inner, &call)))
            }
            "size_hint" | "len" => {
                let (result, empty) = if method_name.as_str() == "len" {
                    ("u64", "0u64")
                } else {
                    ("(u64, Option<u64>)", "(0u64, Option<u64>.Some(0u64))")
                };
                let call = if let Some((key, name, mutable)) = &concrete {
                    if *mutable {
                        return None;
                    }
                    self.calls.push(Call {
                        target: *key,
                        handles_error: false,
                        origins: vec![None],
                    });
                    format!("{name}({{value}})")
                } else {
                    self.operations.push(Operation {
                        owner: tr,
                        method,
                        name: method_name.as_str().into(),
                        declaration: format!("fn {method_name}(arg0: Self) -> {result}"),
                        result: result.into(),
                        arg_count: 1,
                        fallible: false,
                        error_value: false,
                        constant: false,
                        projection: None,
                        method_types: Vec::new(),
                        nested_witness: None,
                        witness: None,
                        byte_buffer_args: Vec::new(),
                    });
                    format!("{owner_name}.{method_name}({{value}})")
                };
                let call = call.replace("{value}", &inner);
                Some(Ok(format!(
                    "match {place}.iter {{ .None => {empty}, .Some({inner}) => {call} }}"
                )))
            }
            _ => None,
        }
    }

    // An Extend implementation may observe the source type or ignore its
    // items. Dispatch once per call, with a witness for that constructor.
    fn extend_singleton(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        item: &'tcx Expr<'tcx>,
        operation: &str,
    ) -> Code {
        let site = self.check.node_args(expr.hir_id);
        let owner = site.type_at(0);
        let element = site.type_at(1);
        if self.check.expr_ty(receiver).peel_refs() != owner
            || !self.local_field_place(receiver)
            || self.check.expr_ty(item) != element
            || self.expr_local(item).is_none()
            || !matches!(element.kind(), ty::Param(_))
            || self.program.types.is_copy(element)
        {
            return Err("unproven singleton extension".into());
        }
        let place = self
            .exclusive_place(receiver, &mut Vec::new())?
            .ok_or("extension place")?;
        let value = self.value(item)?;
        let witness = self.tcx.mk_args(&[owner.into(), element.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern(operation), witness));
        self.program.types.witness_declarations.borrow_mut().insert(
            operation.into(),
            format!("pub trait {operation}<A> {{\n    fn extend(mut collection: Self, move item: A)\n}}"),
        );
        Ok(format!("{operation}.extend<{}>(mut {place}, move {value})", self.ty(owner)?))
    }

    pub(super) fn normalized_item(&self, assoc: DefId, owner: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let projected = Ty::new_projection(self.tcx, ty::IsRigid::No, assoc, [owner]);
        self.tcx.try_normalize_erasing_regions(
            ty::TypingEnv::post_analysis(self.tcx, self.id),
            ty::Unnormalized::new_wip(projected),
        ).ok()
    }

    // The iterator may override fold, even when next is also available.
    // Dispatch on its actual type and pass the callback itself exactly once.
    fn forward_fold(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        reverse: bool,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let site = self.check.node_args(expr.hir_id);
        let receiver_ty = self.check.expr_ty(receiver);
        let accumulator = self.check.expr_ty(init);
        let closure = matches!(callback.kind, E::Closure(_)) && accumulator.is_unit();
        // A closure may adapt moved items while borrowing one accumulator
        // callback. Keep that capture live through nested iterator calls.
        let adapter = if matches!(accumulator.kind(), ty::Param(_))
            && self.expr_local(init).is_some()
            && let E::Closure(closure) = callback.kind
            && let [capture] = self.tcx.closure_captures(closure.def_id)
            && capture.place.projections.is_empty()
            && matches!(capture.info.capture_kind, ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable))
            && let ty::Param(param) = capture.place.base_ty.kind()
        {
            self.program.functions[&self.key].callables.get(&param.index)
                .is_some_and(|callable| callable.moves == [true, true])
        } else {
            false
        };
        if reverse && !adapter {
            return None;
        }
        // Fuse::fold consumes its inner iterator if present. Resolve the
        // fold witness on that iterator so a custom fold is preserved.
        let fused = crate::types::is_std_iter_fuse(tcx, receiver_ty);
        let iterator = if fused {
            let ty::Adt(_, args) = receiver_ty.kind() else { return None };
            if closure || !self.local_field_place(receiver) {
                return None;
            }
            args.type_at(0)
        } else {
            receiver_ty
        };
        if !closure && !adapter {
            let ty::Param(f) = self.check.expr_ty(callback).kind() else {
                return None;
            };
            let callable = self.program.functions[&self.key].callables.get(&f.index)?;
            if callable.moves != [true, true]
                || !matches!(accumulator.kind(), ty::Param(_) | ty::Alias(..))
                || self.expr_local(init).is_none()
                || self.expr_local(callback).is_none()
            {
                return None;
            }
        }
        let into_iter = matches!(receiver.kind, E::MethodCall(_, input, [], _)
            if self.expr_local(input).is_some()
                && self.check.type_dependent_def_id(receiver.hir_id)
                    .and_then(|method| tcx.trait_of_assoc(method))
                    .is_some_and(|owner| tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner)));
        if self.key.args.is_some()
            || !(self.local_field_place(receiver) || into_iter)
            || !matches!(iterator.kind(), ty::Param(_) | ty::Alias(..))
            || site.type_at(0) != receiver_ty
            || site.type_at(1) != accumulator
            || site.type_at(2) != self.check.expr_ty(callback)
            || !self.check.expr_adjustments(receiver).is_empty()
            || !self.check.expr_adjustments(init).is_empty()
            || !self.check.expr_adjustments(callback).is_empty()
            || self.program.types.is_copy(iterator)
        {
            return None;
        }
        let item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
        let item = self.normalized_item(item, iterator)?;
        if closure {
            if !matches!(init.kind, E::Tup([]))
                || !matches!(item.kind(), ty::Tuple(fields) if !fields.is_empty()
                    && fields.iter().all(|ty| matches!(ty.kind(), ty::Param(_))))
            {
                return None;
            }
        } else if adapter {
            if !matches!(item.kind(), ty::Alias(..)) && !matches!(result_parts(tcx, item),
                Some((ok, err)) if matches!(ok.kind(), ty::Param(_)) && matches!(err.kind(), ty::Param(_)))
            {
                return None;
            }
        } else if !matches!(item.kind(), ty::Param(_) | ty::Alias(..)) {
            return None;
        }
        let witness = if reverse {
            tcx.mk_args(&[iterator.into(), item.into(), accumulator.into()])
        } else {
            tcx.mk_args(&[iterator.into(), item.into()])
        };
        let (operation, method) = if reverse {
            ("BaIteratorRFold", "rfold")
        } else {
            ("BaIteratorFold", "fold")
        };
        self.method_witnesses.push((rustc_span::Symbol::intern(operation), witness));
        self.program.types.witness_declarations.borrow_mut().insert(
            operation.into(),
            if reverse {
                format!("pub trait {operation}<A, B> {{\n    fn {method}(move iter: Self, move init: B, f: (move B, move A) -> B) -> B\n}}")
            } else {
                super::iter::FOLD_WITNESS.into()
            },
        );
        Some((|| {
            let owner = self.ty(iterator)?;
            let source = if fused { self.direct_value(receiver)? } else { self.value(receiver)? };
            let init = self.value(init)?;
            let f = if closure {
                self.tuple_fold_literal(callback, item)?
            } else if adapter {
                self.function_value(callback, Some(&[true, true]))?
            } else {
                self.expr(callback)?
            };
            let call = if reverse {
                format!("{operation}.{method}<{owner}>")
            } else {
                format!("baIteratorFold<{}, {owner}, {}>", self.ty(item)?, self.ty(accumulator)?)
            };
            let fold = |cursor: &str| format!("{call}(move {cursor}, move {init}, {f})");
            if fused {
                let inner = self.unique_local(format!("baFuseInner{}", expr.hir_id.local_id.as_u32()));
                let reduced = fold(&inner);
                Ok(format!("match move {source}.iter {{ .None => {init}, .Some({inner}) => {reduced} }}"))
            } else {
                Ok(fold(&source))
            }
        })())
    }

    // Extend can observe the exact source type. A collection passed as its
    // own source determines the element type through IntoIterator::Item.
    fn extend_self(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let site = self.check.node_args(expr.hir_id);
        let owner = site.type_at(0);
        if !self.key.is_original()
            || !self.projected_receiver(owner)
            || self.check.expr_ty(receiver) != owner
            || self.check.expr_ty(source) != owner
            || site.type_at(2) != owner
            || self.expr_local(receiver).is_none()
            || self.expr_local(source).is_none()
            || !self.check.expr_adjustments(source).is_empty()
            || self.program.types.is_copy(owner)
        {
            return None;
        }
        let into = tcx.get_diagnostic_item(rustc_span::sym::IntoIterator)?;
        let item = crate::types::associated_types(tcx, into).into_iter()
            .find(|&id| tcx.item_name(id).as_str() == "Item")?;
        if site.type_at(1) != self.normalized_item(item, owner)? {
            return None;
        }
        Some((|| {
            let place = self.exclusive_place(receiver, &mut Vec::new())?.ok_or("extension place")?;
            let value = self.value(source)?;
            let witness = tcx.mk_args(&[owner.into()]);
            self.method_witnesses.push((rustc_span::Symbol::intern("BaExtendSelf"), witness));
            self.program.types.witness_declarations.borrow_mut().insert(
                "BaExtendSelf".into(),
                "pub trait BaExtendSelf {\n    fn extend(mut collection: Self, move source: Self)\n}".into(),
            );
            Ok(format!("BaExtendSelf.extend<{}>(mut {place}, move {value})", self.ty(owner)?))
        })())
    }

    // Pass the closure to the cursor's reduce implementation. Even a cursor
    // with a known next method can override reduce and skip calls to it.
    fn forward_reduce(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let site = self.check.node_args(expr.hir_id);
        let cursor = self.check.expr_ty(receiver);
        let E::Closure(closure) = callback.kind else { return None };
        if !self.key.is_original()
            || !tcx.closure_captures(closure.def_id).is_empty()
            || !matches!(cursor.kind(), ty::Param(_) | ty::Alias(..))
            || site.type_at(0) != cursor
            || site.type_at(1) != self.check.expr_ty(callback)
            || !self.check.expr_adjustments(receiver).is_empty()
            || !self.check.expr_adjustments(callback).is_empty()
            || self.program.types.is_copy(cursor)
        {
            return None;
        }
        let ty::Adt(def, args) = *self.check.expr_ty(expr).kind() else { return None };
        let assoc = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
        let item = self.normalized_item(assoc, cursor)?;
        if !tcx.is_lang_item(def.did(), crate::LangItem::Option)
            || args.type_at(0) != item
            || !matches!(item.kind(), ty::Param(_) | ty::Alias(..))
            || self.program.types.is_copy(item)
        {
            return None;
        }
        Some((|| {
            let owner = self.ty(cursor)?;
            let source = self.value(receiver)?;
            let f = self.closure_literal(callback, Some(&[true, true]))?;
            let witness = tcx.mk_args(&[cursor.into(), item.into()]);
            self.method_witnesses.push((rustc_span::Symbol::intern("BaIteratorReduce"), witness));
            self.program.types.witness_declarations.borrow_mut().insert(
                "BaIteratorReduce".into(),
                "pub trait BaIteratorReduce<A> {\n    fn reduce(move iter: Self, f: (move A, move A) -> A) -> Option<A>\n}".into(),
            );
            Ok(format!("BaIteratorReduce.reduce<{owner}>(move {source}, {f})"))
        })())
    }

    // An inline predicate can borrow a stored FnMut through an immutable
    // local alias. Its other captures must already be function parameters
    // with a callable ABI, independent of the loan holder.
    pub(super) fn predicate_borrow(
        &self,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Option<hir::HirId>)> {
        let E::Closure(closure) = callback.kind else { return Some((callback, None)) };
        let mut loan = None;
        for capture in self.tcx.closure_captures(closure.def_id) {
            let key = capture.get_root_variable();
            if let ty::Param(param) = capture.place.base_ty.kind()
                && self.program.functions[&self.key].callables.contains_key(&param.index)
                && matches!(self.tcx.parent_hir_node(key), hir::Node::Param(_))
                && capture.place.projections.is_empty()
                && matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
            {
                continue;
            }
            let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(key) else { return None };
            if !matches!(capture.info.capture_kind,
                ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable | ty::BorrowKind::UniqueImmutable))
                || !matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::NONE, id, _, None) if id == key)
                || !self.transparent_reference_places.contains(&key)
                || loan.is_some()
            {
                return None;
            }
            loan = Some((local.init?, Some(key)));
        }
        loan
    }

    // The cursor and the predicate are distinct fields of one exclusive
    // borrow. Blood borrows the root for a method call, so stage the Copy
    // state separately and restore it even when the predicate rejects.
    fn cursor_predicate_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let E::Field(base, cursor) = receiver.kind else { return None };
        let (borrow, alias) = self.predicate_borrow(callback)?;
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, state) = borrow.kind else {
            return None;
        };
        let E::Field(root, field) = state.kind else { return None };
        let ty::Param(param) = self.check.expr_ty(state).kind() else { return None };
        let iterator = self.check.expr_ty(receiver).peel_refs();
        let owner = self.bound_trait(method, iterator)?;
        let holder = self.check.expr_ty(base).peel_refs().ty_adt_def()?;
        let site = self.check.node_args(e.hir_id);
        if self.program.types.exclusive_view_field(holder.did()) != Some(cursor.name)
            || self.expr_local(base)? != self.expr_local(root)?
            || field.name == cursor.name
            || !self.program.functions[&self.key].copies.contains(&param.index)
            || !crate::types::views::cursor_predicate(tcx, method)
            || site.type_at(0) != iterator
            || site.type_at(1) != self.check.expr_ty(callback)
            || track_caller(tcx, method)
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let item = super::iter::recv_item(tcx, env, iterator)?;
        let (witness, reference) = tcx.param_env(self.id).caller_bounds().find_map(|clause| {
            let bound = tcx.instantiate_bound_regions_with_erased(clause.as_trait_clause()?).trait_ref;
            if bound.self_ty() != self.check.expr_ty(state) { return None; }
            let (name, ty::ClosureKind::FnMut, inputs) =
                crate::program::field_callback::witness(tcx, bound)? else { return None };
            let normalized = tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(inputs)).ok()?;
            matches!(normalized.as_slice(), [arg] if matches!(arg.kind(),
                ty::Ref(_, inner, hir::Mutability::Not) if *inner == item)).then_some((name, bound))
        })?;
        let identity = ty::GenericArgs::identity_for_item(tcx, method);
        let method_types = method_type_arguments(tcx, method, identity);
        let name = format!("{}_{}", tcx.item_name(method), method_types.first()?.0);
        self.operations.push(Operation {
            owner,
            method,
            declaration: format!("fn {name}(mut arg0: Self, arg1: (Self_Item) -> bool) -> Option<Self_Item>"),
            name: name.clone(),
            result: "Option<Self_Item>".into(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types,
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        self.propagated_refs.borrow_mut().push(reference);
        Some((|| {
            let slot = self.direct_value(state)?;
            let place = self.direct_value(receiver)?;
            let temp = self.unique_local("baPredicate".into());
            let result = self.unique_local("baResult".into());
            let owner = trait_name(tcx, owner);
            let ty = self.ty(self.check.expr_ty(state))?;
            let predicate = if let Some(key) = alias {
                self.predicate_literal(callback, key, &temp, &[false])?
            } else {
                let element = self.ty(item)?;
                let input = self.unique_local("baInput".into());
                format!("{{ ({input}: {element}) -> bool => {witness}.invoke(mut {temp}, {input}) }}")
            };
            Ok(super::block(&[
                format!("let {temp}: {ty} = {slot}"),
                format!("let {result} = {owner}.{name}(mut {place}, {predicate})"),
                format!("{slot} = {temp}"),
                format!("move {result}"),
            ]))
        })())
    }

    pub(super) fn trait_operation(&mut self, e: &'tcx Expr<'tcx>, capture: bool) -> Option<Code> {
        let E::MethodCall(_, receiver, args, _) = e.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        if let [predicate] = args && let Some(code) = self.query_any(e, receiver, predicate) {
            return Some(code);
        }
        if args.is_empty() && let Some(code) = self.collect_result(e, receiver) {
            return Some(code);
        }
        if let [callback] = args
            && let Some(call) = self.cursor_predicate_call(e, method, receiver, callback)
        {
            return Some(call);
        }
        // Reduce closure terminals on an iterator temporary or a generic
        // cursor. Rust inserts a mutable borrow for owned cursors too.
        if self.owned_fold_field(e) {
            return None;
        }
        let terminal_name = self.tcx.item_name(method);
        if terminal_name.as_str() == "try_for_each"
            && self.projected_reborrow(e, receiver).is_some()
        {
            return Some(self.reduce(e, receiver, terminal_name.as_str(), args));
        }
        if self.program.functions[&self.key].result_loan.is_some_and(|(_, site)| site == e.hir_id) {
            return Some(self.reduce(e, receiver, terminal_name.as_str(), args));
        }
        if matches!(terminal_name.as_str(), "all" | "any" | "find" | "find_map" | "rfind" | "try_fold")
            && (self.direct_opaque_into_receiver(receiver)
                || (self.iterator_cursor_place(method, receiver)
                    && args.last().is_some_and(|arg| matches!(arg.kind, E::Closure(_)))
                    && matches!(
                        self.check.expr_ty_adjusted(receiver).kind(),
                        ty::Ref(_, inner, hir::Mutability::Mut)
                            if matches!(inner.kind(), ty::Param(_))
                                || (terminal_name.as_str() == "find_map"
                                    && self.enumerated_cursor(receiver).is_some())
                    )))
        {
            return None;
        }
        let receiver_ty = self.check.expr_ty(receiver);
        if let [source] = args
            && crate::types::extend_method(self.tcx, method)
            && let Some(code) = self.extend_self(e, receiver, source)
        {
            return Some(code);
        }
        if let [callback] = args
            && self.iterator_method(e, "reduce")
            && let Some(code) = self.forward_reduce(e, receiver, callback)
        {
            return Some(code);
        }
        if matches!(receiver_ty.peel_refs().kind(), ty::Param(_))
            && let Some((item, operation)) = crate::types::extend_singleton(self.tcx, &self.check, method, args)
        {
            return Some(self.extend_singleton(e, receiver, item, operation));
        }
        if let [init, callback] = args
            && (self.iterator_method(e, "fold") || (terminal_name.as_str() == "rfold"
                && self.tcx.trait_of_assoc(method).is_some_and(|tr| Some(tr) == self.double_ended_trait())))
            && let Some(code) = self.forward_fold(e, receiver, init, callback, terminal_name.as_str() == "rfold")
        {
            return Some(code);
        }
        // A projected trait argument can remain generic even when rustc
        // has selected the concrete impl. Let ordinary method lowering
        // invoke that impl with the resolved method arguments.
        if self.key.is_partial()
            && method.is_local()
            && self.tcx.trait_of_assoc(method).is_some()
            && !receiver_ty.has_non_region_param()
            && self.resolved(method, self.check.node_args(e.hir_id)).0 != method
        {
            return None;
        }
        if !capture
            && self.forwarded_iterator_next(e)
            && let ty::Ref(_, inner, hir::Mutability::Mut) = *receiver_ty.kind()
            && self.check.node_args(e.hir_id).type_at(0) == receiver_ty
        {
            let (target, actual) = self.resolved(method, self.tcx.mk_args(&[inner.into()]));
            if target.is_local() {
                return Some(self.call_key(target, actual).and_then(|key| {
                    self.invoke_instantiated(key, &[receiver], None, Some(actual), None, None)
                }));
            }
        }
        if let Some(tr) = self.tcx.trait_of_assoc(method) {
            // VecDeque is stored in logical order and its owning iterator
            // has the same representation, including after a rotation.
            if self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
                && self.tcx.item_name(method).as_str() == "into_iter"
                && self.check.expr_adjustments(receiver).is_empty()
                && let ty::Adt(def, types) = self.check.expr_ty(receiver).kind()
                && self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                && self.program.types.global_allocator(types)
                && self.program.types.deque_into_iter_item(self.check.expr_ty(e)) == Some(types.type_at(0))
            {
                return Some(self.value(receiver));
            }
            // `vec::IntoIter<T>` is represented by its backing Vec, so the
            // initial conversion of an owned Vec is the identity. This must
            // not become a synthetic operation on the owner of `T`: cloning
            // the elements would introduce panics and effects Rust does not
            // perform, while moving them is exact in this representation.
            if self
                .tcx
                .is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
                && self.tcx.item_name(method).as_str() == "into_iter"
                && self
                    .program
                    .types
                    .vec_into_iter(self.check.expr_ty(e).peel_refs())
                && self
                    .check
                    .expr_ty(receiver)
                    .peel_refs()
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
            {
                let input = self.check.expr_ty(receiver).peel_refs();
                let value = self.direct_value(receiver).ok()?;
                let value = if matches!(receiver.kind, E::Path(_) | E::Field(..))
                    && !self.program.types.is_copy(input)
                {
                    format!("move {value}")
                } else {
                    value
                };
                return Some(Ok(value));
            }
            if self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                && self.tcx.item_name(method).as_str() == "eq"
                && args.len() == 1
            {
                match self.opaque_eq_machine(receiver, &args[0], method) {
                    Ok(Some(code)) => return Some(Ok(code)),
                    Ok(None) => {}
                    Err(error) => return Some(Err(format!("eq opaque: {error}"))),
                }
            }
            if self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                && matches!(
                    self.tcx.item_name(method).as_str(),
                    "chain" | "cycle" | "fuse" | "enumerate" | "skip" | "take" | "peekable" | "cloned" | "zip"
                )
                && let Some(code) = self.iterator_constructor(e, receiver, args)
            {
                return Some(code);
            }
            // Cycle::next retries exactly once on a fresh clone of the
            // original cursor, even for empty or non-fused iterators.
            if self.tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                && let Some(cursor) = self.key.cycle_parameter(self.tcx)
                && self.key.args?.type_at(cursor.index as usize) == receiver_ty
                && self.local_field_place(receiver)
                && self.check.node_args(e.hir_id).type_at(0) == receiver_ty
            {
                let place = self.direct_value(receiver).ok()?;
                let iterator = self.iterator_next_witness(tr, method);
                let clone = self.clone_witness()?;
                let cycle = self.program.types.external_type(receiver_ty.ty_adt_def()?.did()).ok()?;
                let owner = type_param_name(cursor.name, cursor.index);
                let assoc = self.tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)?;
                let item = self.ty(Ty::new_projection(
                    self.tcx, ty::IsRigid::No, assoc, [receiver_ty],
                )).ok()?;
                self.program.types.witness_declarations.borrow_mut().insert(
                    "baCycleNext".into(),
                    format!("pub fn baCycleNext<A: std.Storable, I: {iterator}<A> + {clone} + std.Storable>(mut cursor: {cycle}<I>) -> Option<A> {{
    match {iterator}.next(mut cursor.iter) {{
        .Some(item) => .Some(item),
        .None => {{
            cursor.iter = {clone}.clone_op(cursor.orig)
            {iterator}.next(mut cursor.iter)
        }}
    }}
}}"),
                );
                return Some(Ok(format!("baCycleNext<{item}, {owner}>(mut {place})")));
            }
            if let Some(code) = self.peekable_iterator_operation(e, tr, method, receiver, args) {
                return Some(code);
            }
            if let Some(code) = self.rev_iterator_operation(tr, method, receiver, args) {
                return Some(code);
            }
            if let Some(code) = self.fuse_iterator_operation(e, tr, method, receiver, args) {
                return Some(code);
            }
        }
        // An iterator implementation inside a dependency is opaque to this
        // crate's witness emitter: even when its type is nominal, Blood has no
        // all-or-nothing impl block for it. Do not emit a requirement that can
        // never be satisfied; static external MIR inlining may still prove the
        // exact body later in ordinary method lowering.
        if self.tcx.trait_of_assoc(method) == self.tcx.lang_items().iterator_trait()
            && receiver_ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| !def.did().is_local())
        {
            return None;
        }
        if self.tcx.trait_of_assoc(method) == self.tcx.lang_items().iterator_trait()
            && self.tcx.item_name(method).as_str() == "collect"
            && !matches!(receiver_ty.peel_refs().kind(), ty::Param(_) | ty::Alias(..))
        {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let overridden =
                ty::Instance::try_resolve(self.tcx, env, method, self.check.node_args(e.hir_id))
                    .ok()
                    .flatten()
                    .is_some_and(|instance| instance.def_id() != method);
            if !overridden {
                return None;
            }
        }
        let witness = self.program.functions[&self.key]
            .mutable_virtual_calls
            .get(&e.hir_id)
            .filter(|owner| self.tcx.trait_of_assoc(method) == Some(**owner));
        let tr = witness.copied().or_else(|| self.bound_trait(method, receiver_ty)).or_else(|| {
            let tr = self.tcx.trait_of_assoc(method)?;
            // A concrete crate-local writer still needs trait dispatch for
            // write_fmt: inheriting the default is not the same as calling a
            // write_fmt override, and the witness encodes exactly the impl
            // selected for this type.
            if crate::program::std_io_trait(self.tcx, tr)
                && self.tcx.item_name(method).as_str() == "write_fmt"
                && !receiver_ty.has_non_region_param()
                && matches!(receiver_ty.peel_refs().kind(), ty::Adt(def, _) if def.did().is_local())
            {
                return Some(tr);
            }
            let parents = self.tcx.generics_of(tr).count();
            let has_receiver = self.tcx
                .opt_associated_item(method)
                .is_some_and(|item| item.is_method());
            let projected_trait_argument = self
                .check
                .node_args(e.hir_id)
                .iter()
                .take(parents)
                .skip(usize::from(has_receiver))
                .filter_map(|arg| arg.as_type())
                .any(|ty| {
                    ty.walk()
                        .filter_map(|arg| arg.as_type())
                        .any(|part| self.projected_receiver(part))
                });
            let nested_conversion = self.tcx.is_diagnostic_item(rustc_span::sym::Into, tr)
                && self.program.functions[&self.key].nested_projections.contains_key(&receiver_ty)
                && self.projected_conversion_bound(tr, method, self.check.node_args(e.hir_id)).is_some();
            (self.projected_receiver(receiver_ty) || projected_trait_argument || nested_conversion).then_some(tr)
        })?;
        if let ty::Param(param) = receiver_ty.peel_refs().kind() {
            let path = self.tcx.def_path_str(tr);
            let wanted: &[rustc_span::Symbol] = match path.as_str() {
                "core::cmp::PartialEq" | "std::cmp::PartialEq" => {
                    &[rustc_span::sym::Eq, rustc_span::sym::Ord]
                }
                "core::cmp::PartialOrd"
                | "std::cmp::PartialOrd"
                | "core::cmp::Ord"
                | "std::cmp::Ord" => &[rustc_span::sym::Ord],
                _ => &[],
            };
            let native = !wanted.is_empty()
                && self.tcx.param_env(self.id).caller_bounds().any(|clause| {
                    let Some(bound) = clause.as_trait_clause() else {
                        return false;
                    };
                    let tr = bound.skip_binder();
                    matches!(tr.self_ty().kind(), ty::Param(p) if p.index == param.index)
                        && wanted
                            .iter()
                            .any(|item| self.tcx.is_diagnostic_item(*item, tr.def_id()))
                });
            if native {
                return None;
            }
        }
        if crate::program::std_io_trait(self.tcx, tr)
            && self.tcx.item_name(method).as_str() == "write_fmt"
            && let [template] = args
            && let Some(rendered) = self.io_fmt_arguments(template).ok()?
        {
            self.expr_substitutions.insert(template.hir_id, rendered);
        }
        let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
        Some(self.call_operation(e, tr, method, &all, capture))
    }

    // The method uses a shared autoref of exactly one overloaded deref.
    // Keep the view internal to this call and return only owned results.
    pub(super) fn projected_deref_read(&self, e: &'tcx Expr<'tcx>) -> Option<(DefId, Ty<'tcx>)> {
        let E::MethodCall(_, receiver, _, _) = e.kind else {
            return None;
        };
        let tcx = self.tcx;
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        let tr = tcx.trait_of_assoc(method)?;
        if !tr.is_local() || tcx.generics_of(method).count() != 1 {
            return None;
        }
        let [deref, borrow] = self.check.expr_adjustments(receiver) else {
            return None;
        };
        use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
        let ty::Ref(_, target, hir::Mutability::Not) = *borrow.target.kind() else {
            return None;
        };
        let ty::Alias(_, alias) = target.kind() else {
            return None;
        };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else {
            return None;
        };
        let output = self.check.raw.expr_ty(e);
        if self.program.types.borrowed(output)
            || !output.walk().filter_map(|arg| arg.as_type()).any(|part| {
                let ty::Alias(_, result) = part.kind() else {
                    return false;
                };
                let ty::AliasTyKind::Projection { def_id: item } = result.kind else {
                    return false;
                };
                tcx.parent(item) == tr
                    && result.args.type_at(0) == target
                    && crate::types::projection_copy(tcx, item)
                    && NestedProjection::from_type(part).is_some()
            })
        {
            return None;
        }
        (matches!(deref.kind, Adjust::Deref(DerefAdjustKind::Overloaded(ref op)) if op.mutbl == hir::Mutability::Not)
            && matches!(borrow.kind, Adjust::Borrow(_))
            && deref.target == target
            && tcx.lang_items().deref_trait() == Some(tcx.parent(def_id))
            && alias.args.type_at(0) == self.check.raw.expr_ty(receiver)
            && self.check.raw.node_args(e.hir_id).type_at(0) == target
        ).then_some((tr, self.check.instantiate(target)))
    }

    // Dispatch on the projection itself so a caller type parameter stays
    // in scope, including when the projection is the source of an Into<T>
    // conversion. Nested projections may also use proven scalar constructors.
    pub(super) fn projected_conversion_bound(
        &self,
        tr: DefId,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
    ) -> Option<(String, ty::TraitRef<'tcx>)> {
        let tcx = self.tcx;
        let into = tcx.is_diagnostic_item(rustc_span::sym::Into, tr);
        if (!tr.is_local() && !into) || site.len() != 2 || tcx.generics_of(tr).count() != 2 {
            return None;
        }
        let parameter = site[1].as_type()?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        // A scalar conversion on a named nested projection can dispatch
        // through its own witness when rustc proves the complete bound.
        let (from, to) = if into { (0, 1) } else { (1, 0) };
        if parameter.is_numeric() && !wide_int(parameter)
            && let Some((_, name)) = self.program.functions[&self.key]
                .nested_projections.get(&site.type_at(0))
            && let sig = tcx.fn_sig(method).instantiate_identity().skip_binder()
            && matches!(sig.inputs(), [arg] if arg.is_param(from)) && sig.output().is_param(to)
            && sig.safety().is_safe() && self.program.types.encodes_trait_type_parameters(tr)
            && self.trait_bound_proven_full(method, tr, 0, site)
        {
            return Some((name.clone(), ty::TraitRef::from_assoc(tcx, tr, site)));
        }
        if !(matches!(parameter.kind(), ty::Param(_)) || !into && parameter == tcx.types.f64)
            || !self.program.types.encodes_trait_type_parameters(tr)
            || !tcx.type_is_copy_modulo_regions(env, parameter)
            || (into && !tcx.type_is_copy_modulo_regions(env, site.type_at(0)))
        {
            return None;
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_binder();
        if !matches!(sig.inputs(), [arg] if arg.is_param(from)) || !sig.output().is_param(to) {
            return None;
        }
        self.exact_projection_bound(tr, site)
    }

    pub(super) fn exact_projection_bound(
        &self,
        tr: DefId,
        site: ty::GenericArgsRef<'tcx>,
    ) -> Option<(String, ty::TraitRef<'tcx>)> {
        self.tcx.param_env(self.id).caller_bounds().find_map(|clause| {
            let bound = clause.as_trait_clause()?.no_bound_vars()?;
            if bound.polarity != ty::ClausePolarity::Positive
                || bound.def_id() != tr
                || bound.trait_ref.args != site
            {
                return None;
            }
            let name = self.program.types.signature_type(bound.self_ty()).ok()?;
            self.program.functions[&self.key]
                .projections
                .contains(&name)
                .then_some((name, bound.trait_ref))
        })
    }

    // A static trait method used as a function value has the same virtual
    // meaning as calling it once on the closure input. Restrict this to an
    // exact caller-visible bound so the generated witness is the one Rust
    // selected; concrete or inferred-only implementations stay conservative.
    pub(super) fn static_trait_function_value(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        expected_moves: Option<&[bool]>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        if tcx.generics_of(method).own_params.iter().any(|param| {
            matches!(
                param.kind,
                ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
            )
        }) {
            return None;
        }
        let implementor = site.first().and_then(|arg| arg.as_type())?;
        let ty::Param(param) = implementor.kind() else {
            return None;
        };
        let exact_bound = tcx.param_env(self.id).caller_bounds().any(|clause| {
            clause.as_trait_clause().is_some_and(|bound| {
                let no_vars = bound.no_bound_vars();
                no_vars.is_some_and(|bound| {
                    bound.polarity == ty::ClausePolarity::Positive
                        && bound.def_id() == tr
                        && bound.trait_ref.args == site
                })
            })
        });
        if !exact_bound || !self.program.functions[&self.key].traits.contains(&(tr, param.index)) {
            return None;
        }
        let sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method).instantiate(tcx, site).skip_normalization(),
        );
        if sig.safety().is_unsafe()
            || sig.inputs().len() != 1
            || sig.inputs()[0].is_ref()
            || sig.output().is_ref()
        {
            return None;
        }
        let consume_input = !sig.inputs()[0].is_ref()
            && !self.program.types.is_copy(sig.inputs()[0].peel_refs());
        if expected_moves.is_some_and(|moves| moves != [consume_input]) {
            return None;
        }
        let input = self.ty(sig.inputs()[0]).ok()?;
        let output = self.ty(sig.output()).ok()?;
        let mode = if consume_input { "move " } else { "" };
        Some((|| {
            let call = self.lower_operation(e, tr, method, &[], false, Some(site), &["baCallback0"])?;
            Ok(format!(
                "{{ ({mode}baCallback0: {input}) -> {output} => {call} }}"
            ))
        })())
    }

    pub(super) fn call_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        capture: bool,
    ) -> Code {
        self.call_operation_with_site(e, tr, method, args, capture, None)
    }

    pub(super) fn call_operation_with_site(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        capture: bool,
        site_override: Option<ty::GenericArgsRef<'tcx>>,
    ) -> Code {
        if let Some(call) = self.detached_operation(method, args, e)
        {
            return Ok(call);
        }
        self.lower_operation(e, tr, method, args, capture, site_override, &[])
    }

    // Option::map supplies a payload binding instead of a Rust
    // argument expression. Dispatch a static function item through the same
    // witness as a direct call, including its associated output type.
    pub(super) fn mapped_trait_item(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        payload: &str,
        source: &'tcx Expr<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        let ty::FnDef(method, args) = *self.check.raw.expr_ty(expr).kind() else {
            return None;
        };
        let tr = tcx.trait_of_assoc(method)?;
        let site = args.skip_binder();
        let ty::Param(receiver) = site.type_at(0).kind() else {
            return None;
        };
        if !matches!(expr.kind, E::Path(_))
            || !tr.is_local()
            || !tcx.generics_of(method).own_params.is_empty()
            || !self.program.types.encodes_trait_type_parameters(tr)
            || track_caller(tcx, method)
        {
            return None;
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [input] = sig.inputs() else {
            return None;
        };
        let source_ty = self.check.expr_ty(source).peel_refs();
        let borrowed = self.program.types.borrowed(source_ty) || self.program.types.borrowed(output);
        if borrowed {
            // &[Self::Item] -> &Self can use the direct call's Copy result.
            // The Some payload is a shared view, never an owned slice.
            let ty::Ref(region, slice, hir::Mutability::Not) = *input.kind() else {
                return None;
            };
            let ty::Slice(element) = *slice.kind() else {
                return None;
            };
            let ty::Alias(_, projection) = element.kind() else {
                return None;
            };
            let ty::AliasTyKind::Projection { def_id } = projection.kind else {
                return None;
            };
            if site.len() != 1
                || sig.safety().is_unsafe()
                || !matches!(region.kind(), ty::ReBound(..))
                || tcx.parent(def_id) != tr
                || projection.args.len() != 1
                || projection.args.type_at(0) != tcx.types.self_param
                || !matches!(*sig.output().kind(), ty::Ref(out, target, hir::Mutability::Not)
                    if region == out && target == tcx.types.self_param)
                || !tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(tcx, method),
                    tcx.types.self_param,
                )
            {
                return None;
            }
        } else {
            let ty::Param(formal) = input.kind() else {
                return None;
            };
            if formal.index == 0
                || !matches!(site.type_at(formal.index as usize).kind(), ty::Alias(_, alias)
                    if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                        if tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, def_id)))
                || !has_owner_projection(tcx, tr, None, sig.output())
                || !matches!(sig.output().kind(), ty::Alias(..))
            {
                return None;
            }
        }
        if self.key.args.is_some() {
            let instantiated = self.check.instantiate(site);
            let (target, actual) = self.resolved(method, instantiated);
            if target == method || !target.is_local() || track_caller(tcx, target) {
                return None;
            }
            if borrowed {
                let item = instantiated.type_at(0);
                if item.has_non_region_param()
                    || self.program.types.borrowed(item)
                    || !self.program.types.snapshot_cloneable_data(item)
                {
                    return None;
                }
                return Some(self.call_key(target, actual).and_then(|key| {
                    if self.program.functions.get(&key).is_some_and(|function| {
                        !function.effects.mutable.is_empty() || function.loan_projection.is_some()
                    }) {
                        return Err("unsupported borrowed callback".into());
                    }
                    self.invoke_instantiated(key, &[source], Some(payload), Some(actual), None, None)
                }));
            }
            return Some(self.callback(target, actual, &[payload], false));
        }
        if !self.program.functions[&self.key].traits.contains(&(tr, receiver.index)) {
            return None;
        }
        Some(self.lower_operation(expr, tr, method, &[], false, Some(site), &[payload]))
    }

    // Blood cannot quantify a method over an iterator type. Lift the
    // instantiated input types onto a separate trait for this method.
    // Rust supplies an exclusive iterator borrow by value, which must stay
    // a mutable place all the way through the witness.
    pub(super) fn borrowed_iterator_method(
        &mut self,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        site: ty::GenericArgsRef<'tcx>,
        prefix: Option<&'tcx Expr<'tcx>>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        if !tr.is_local()
            || tcx.generics_of(tr).count() != 1
            || (self.key.args.is_some() && self.key.cycle_parameter(tcx).is_none())
            || site.len() != 2
            || !(1..=2).contains(&args.len())
        {
            return None;
        }
        let ty::Param(owner) = site[0].as_type()?.kind() else {
            return None;
        };
        let borrowed = if prefix.is_some() {
            self.check.expr_ty(args[0])
        } else {
            site[1].as_type()?
        };
        let ty::Ref(_, iter, hir::Mutability::Mut) = *borrowed.kind() else {
            return None;
        };
        let source = match iter.kind() {
            ty::Adt(_, args) if crate::types::is_std_iter_fuse(tcx, iter)
                || self.key.cycle_parameter(tcx).is_some_and(|p| {
                    self.key.args.is_some_and(|site| site.type_at(p.index as usize) == iter)
                }) => args.type_at(0),
            _ => iter,
        };
        let ty::Param(cursor) = source.kind() else {
            return None;
        };
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if sig.safety().is_unsafe()
            || sig.inputs().len() != args.len()
            || !self.caller_param_has_trait(cursor.index, tcx.lang_items().iterator_trait()?)
            || !self.caller_param_has_trait(owner.index, tr)
            || !matches!(sig.inputs()[0].kind(), ty::Param(p) if p.index == 1)
            || !matches!(sig.output().kind(), ty::Adt(def, args)
                if tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    && args.type_at(0) == tcx.types.self_param)
            || !tcx.param_env(method).caller_bounds().any(|clause| {
                clause.as_trait_clause().is_some_and(|bound| {
                    let bound = bound.skip_binder();
                    bound.self_ty() == sig.inputs()[0]
                        && tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, bound.def_id())
                })
            })
        {
            return None;
        }
        let owner = type_param_name(owner.name, owner.index);
        let kind = if prefix.is_some() { "BaPrefixedIterMethod" } else { "BaIterMethod" };
        let name = format!("{kind}_{}", tcx.def_path_str(method).replace("::", "_"));
        let mut arguments = vec![self.ty(iter).ok()?];
        if let Some(first) = prefix {
            if args.len() != 1 { return None; }
            arguments.push(self.ty(self.check.expr_ty(first)).ok()?);
        }
        if let Some(second) = sig.inputs().get(1) {
            let ty::Ref(_, inner, hir::Mutability::Mut) = *second.kind() else {
                return None;
            };
            let ty::Alias(_, alias) = inner.kind() else {
                return None;
            };
            let ty::AliasTyKind::Projection { def_id } = alias.kind else {
                return None;
            };
            if tcx.parent(def_id) != tr
                || alias.args.len() != 1
                || alias.args.type_at(0) != tcx.types.self_param
            {
                return None;
            }
            let ty::Ref(_, buffer, hir::Mutability::Mut) = *self.check.expr_ty_adjusted(args[1]).kind() else {
                return None;
            };
            if buffer.is_ref() {
                return None;
            }
            arguments.push(self.ty(buffer).ok()?);
        }
        if self.iterator_methods.iter().any(|other| {
            other.name == name && other.owner == owner && other.arguments != arguments
        }) {
            return Some(Err("conflicting iterator method witnesses".into()));
        }
        let mut places = Vec::new();
        let mut setup = Vec::new();
        for arg in args {
            if !matches!(self.check.expr_ty(arg).kind(), ty::Ref(_, _, hir::Mutability::Mut))
                || self.check.expr_ty(arg) != self.check.expr_ty_adjusted(arg)
            {
                return Some(Err("adjusted iterator method place".into()));
            }
            let Ok(Some(place)) = self.exclusive_place(arg, &mut setup) else {
                return Some(Err("iterator method requires exclusive places".into()));
            };
            if !setup.is_empty() {
                return Some(Err("computed iterator method place".into()));
            }
            places.push(format!("mut {place}"));
        }
        if let Some(first) = prefix {
            let item = match self.value(first) {
                Ok(item) => item,
                Err(err) => return Some(Err(err)),
            };
            places.push(format!("move {item}"));
        }
        let call = format!("{name}.apply<{owner}>({})", places.join(", "));
        self.iterator_methods.push(IteratorMethod {
            kind: if prefix.is_some() {
                IteratorMethodKind::PrefixedCollect
            } else {
                IteratorMethodKind::Collect
            },
            owner,
            name,
            arguments,
        });
        Some(Ok(call))
    }

    // An associated buffer may expose only part of its storage. Call
    // AsRef or AsMut once and keep the slice tied to its actual owner.
    pub(super) fn option_slice_types(
        &self,
        e: &'tcx Expr<'tcx>,
        mode: hir::Mutability,
    ) -> Option<(String, String)> {
        let E::MethodCall(_, receiver, [], _) = e.kind else { return None };
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        let tcx = self.tcx;
        let (tr, op) = match mode {
            hir::Mutability::Mut => (sym::AsMut, "as_mut"),
            hir::Mutability::Not => (sym::AsRef, "as_ref"),
        };
        if !tcx.is_diagnostic_item(tr, tcx.trait_of_assoc(method)?)
            || tcx.item_name(method).as_str() != op
            || !self.local_field_place(receiver)
            || !self.key.is_original()
            || self.check.expr_adjustments(receiver).iter().any(|adjustment| {
                !matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_))
            })
        {
            return None;
        }
        let site = self.check.node_args(e.hir_id);
        let buffer = site.type_at(0);
        let target = site.type_at(1);
        let ty::Slice(value) = *target.kind() else { return None };
        let item = self.program.types.option_payload(value)?;
        let ty::Alias(_, buffer_alias) = buffer.kind() else { return None };
        let ty::Alias(_, item_alias) = item.kind() else { return None };
        let ty::AliasTyKind::Projection { def_id: buf } = buffer_alias.kind else { return None };
        let ty::AliasTyKind::Projection { def_id: elem } = item_alias.kind else { return None };
        if tcx.parent(buf) != tcx.parent(elem)
            || buffer_alias.args != item_alias.args
            || buffer_alias.args.len() != 1
            || !matches!(buffer_alias.args.type_at(0).kind(), ty::Param(_))
            || self.check.expr_ty(receiver).peel_refs() != buffer
            || !matches!(self.check.expr_ty(e).kind(), ty::Ref(_, out, m) if *m == mode && *out == target)
        {
            return None;
        }
        let owner = self.ty(buffer).ok()?;
        let element = self.ty(item).ok()?;
        let function = &self.program.functions[&self.key];
        if !function.projections.contains(&owner) || !function.projections.contains(&element) {
            return None;
        }
        Some((owner, element))
    }

    // Consume the exclusive slice loan in a single get_mut, then the
    // selected slot in a single Option::take. The branch can update the
    // cursor before the take, so retain the original index independently.
    pub(super) fn take_projected_slot(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        local: &'tcx hir::LetStmt<'tcx>,
        tail: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(init) = local.init else { return Ok(None) };
        let E::MethodCall(_, receiver, [], _) = init.kind else { return Ok(None) };
        let projected = self.option_slice_types(init, hir::Mutability::Mut);
        if projected.is_none() {
            // A monomorphized array has a standard identity AsMut. Avoid
            // manufacturing a new witness for a concrete specialization.
            let ty::Array(cell, _) = *self.check.expr_ty(receiver).peel_refs().kind()
                else { return Ok(None) };
            if !self.local_field_place(receiver)
                || !self.as_mut_identity_place(init, receiver)
                || !matches!(self.check.expr_ty(init).peel_refs().kind(), ty::Slice(t) if *t == cell)
                || !self.program.types.option_payload(cell).is_some_and(|ty| ty.is_primitive())
            {
                return Ok(None);
            }
        }
        let PatKind::Binding(hir::BindingMode::NONE, view, _, None) = local.pat.kind
            else { return Ok(None) };
        let E::If(cond, yes, Some(no)) = tail.kind else { return Ok(None) };
        let E::Let(test) = cond.kind else { return Ok(None) };
        let E::MethodCall(_, slice, [index], _) = test.init.kind else { return Ok(None) };
        let Some(inner) = self.some_payload(test.pat) else { return Ok(None) };
        let PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF_MUT, slot, _, None) =
            inner.kind else { return Ok(None) };
        let E::Block(branch, None) = yes.kind else { return Ok(None) };
        let Some(take) = branch.expr else { return Ok(None) };
        let E::MethodCall(_, place, [], _) = take.kind else { return Ok(None) };
        if local.els.is_some()
            || self.expr_local(slice) != Some(view)
            || self.expr_local(place) != Some(slot)
            || !self.single_local_use(scope, view)
            || !self.single_local_use(branch, slot)
            || !self.check.type_dependent_def_id(test.init.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["get_mut"]))
            || !self.check.type_dependent_def_id(take.hir_id)
                .is_some_and(|id| self.is_option_method(id) && self.tcx.item_name(id).as_str() == "take")
            || self.check.expr_ty(index) != self.tcx.types.usize
            || self.check.expr_ty(tail) != self.check.expr_ty(take)
            || !matches!(no.kind, E::Block(_, None))
        {
            return Ok(None);
        }
        let source = self.expr(receiver)?;
        let option = self.ty(self.check.expr_ty(take))?;
        let mut lines = Vec::new();
        let at = self.unique_local("baSlotIndex".into());
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        // A view returned by a witness is read only, so the witness itself
        // takes the value out of the slot.
        let (taken, condition) = if let Some((owner, element)) = projected {
            let name = "BaOptionSliceMut";
            self.iterator_methods.push(IteratorMethod {
                kind: IteratorMethodKind::OptionSliceMut,
                owner,
                name: name.into(),
                arguments: vec![element],
            });
            let taken = self.unique_local("baTaken".into());
            let condition = format!("{name}.take_at(mut {source}, {at}) is .Some({taken})");
            (taken, condition)
        } else {
            (format!("std.mem.replace(mut {source}[{at}], {option}.None)"), format!("{at} < {source}.len()"))
        };
        self.expr_substitutions.insert(take.hir_id, taken);
        let found = self.expr(yes);
        self.expr_substitutions.remove(&take.hir_id);
        let found = found?;
        let missing = self.expr(no)?;
        lines.push(format!("if {condition} {found} else {missing}"));
        Ok(Some(block(&lines)))
    }

    // The mutable argument must lower to a view of its owner. In particular,
    // a reversed Range initializer needs a block, which isn't a Blood place.
    fn direct_slice_bounds(&self, range: &'tcx Expr<'tcx>) -> bool {
        let E::Struct(_, fields, hir::StructTailExpr::None) = range.kind else {
            return false;
        };
        let Some(def) = self.check.expr_ty(range).ty_adt_def() else {
            return false;
        };
        let builtin = match fields {
            [_] => self.tcx.is_lang_item(def.did(), crate::LangItem::RangeTo)
                || self.tcx.is_lang_item(def.did(), crate::LangItem::RangeFrom),
            [start, _] => start.ident.name.as_str() == "start"
                && self.tcx.is_lang_item(def.did(), crate::LangItem::Range),
            _ => false,
        };
        builtin && fields.iter().all(|field| {
            let bound = field.expr;
            let input = match bound.kind {
                E::Cast(value, _) if self.check.expr_ty(value).is_integral() => value,
                _ => bound,
            };
            self.check.expr_ty(bound) == self.tcx.types.usize
                && self.check.expr_adjustments(input).is_empty()
                && (self.expr_local(input).is_some()
                    || matches!(input.kind, E::Lit(_))
                    || matches!(input.kind, E::Field(base, _)
                        if self.expr_local(base).is_some()
                            && self.check.expr_adjustments(base).is_empty()
                            && matches!(self.check.expr_ty(base).kind(), ty::Adt(def, _)
                                if def.did().is_local() && def.is_struct())
                            && !self.program.types.is_partial_view(self.check.expr_ty(base))))
        })
    }

    // Keep each nested slice as its own checked range. Combining offsets
    // could hide a failed inner bound or overflow during addition.
    pub(super) fn direct_slice_place(&self, expr: &'tcx Expr<'tcx>, bounded: bool) -> bool {
        match expr.kind {
            E::Path(hir::QPath::Resolved(_, path)) => matches!(path.res, Res::Local(_)),
            // A vector in a field of the receiver is the same storage.
            E::Field(base, _) => {
                self.check.expr_ty(expr).ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
                    && self.direct_slice_place(base, bounded)
            }
            E::Index(base, range, _) => {
                let owner = self.check.expr_ty(base).peel_refs();
                (matches!(owner.kind(), ty::Array(..) | ty::Slice(_))
                    || owner.ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
                    && (self.range_full(range) || bounded && self.direct_slice_bounds(range))
                    && self.direct_slice_place(base, bounded)
            }
            _ => false,
        }
    }

    // Resolving a generic projection can return no Instance even though
    // a final blanket impl covers it. Prove the impl's actual obligations
    // before dispatching to the inherited method body.
    fn blanket_iterator_default(&self, tr: DefId, receiver: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let tcx = self.tcx;
        if tcx.generics_of(tr).count() != 1
            || !projected_into_iter(tcx, receiver)
            || crate::types::associated_types(tcx, tr)
                .iter()
                .any(|&assoc| !tcx.is_diagnostic_item(rustc_span::sym::IteratorItem, assoc))
        {
            return false;
        }
        tcx.all_impls(tr).any(|imp| {
            if tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                || !tcx.defaultness(imp).is_final()
                || tcx.generics_of(imp).count() != 1
                || !matches!(
                    tcx.type_of(imp).instantiate_identity().skip_normalization().kind(),
                    ty::Param(param) if param.index == 0
                )
            {
                return false;
            }
            let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
            let args = tcx.mk_args(&[receiver.into()]);
            let clauses = tcx.clauses_of(imp).instantiate(tcx, args);
            clauses.into_iter().all(|(clause, _)| {
                infcx.predicate_must_hold_modulo_regions(&Obligation::new(
                    tcx,
                    ObligationCause::dummy(),
                    tcx.param_env(self.id),
                    clause.skip_normalization(),
                ))
            })
        })
    }

    // Only an immediate autoref of an owned associated iterator may
    // borrow a fresh local. An indexed place or a dereference could need
    // writeback, and a borrowed result could outlive the temporary.
    fn owned_iterator_receiver(
        &self,
        receiver: &Expr<'tcx>,
        expected: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> bool {
        let actual = self.check.expr_ty(receiver);
        matches!(receiver.kind, E::MethodCall(_, _, [], _))
            && self.check.type_dependent_def_id(receiver.hir_id)
                .is_some_and(|id| self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter))
            && projected_into_iter(self.tcx, actual)
            && matches!(expected.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == actual)
            && matches!(self.check.expr_adjustments(receiver), [borrow]
                if matches!(borrow.kind, Adjust::Borrow(ty::adjustment::AutoBorrow::Ref(..)))
                    && borrow.target == expected)
            && (matches!(output.kind(), ty::Bool | ty::Char | ty::Int(_) | ty::Uint(_) | ty::Float(_))
                || matches!(output.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String)))
    }

    // A concrete use of a generic local impl is valid in Blood only when
    // every instantiated trait predicate has a witness representable here.
    // Lifetime predicates are erased. A mutable trait-object parameter
    // already carries the witness of its principal trait and supertraits.
    fn concrete_open_impl_supported(&self, tr: DefId, implementor: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let Some(imp) = crate::program::covering_impl(tcx, tr, implementor) else {
            return false;
        };
        let formal = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let (ty::Adt(_, formal_args), ty::Adt(_, actual_args)) = (formal.kind(), implementor.kind())
        else {
            return false;
        };
        let mut substitutions = HashMap::new();
        for (formal, actual) in formal_args.iter().zip(actual_args.iter()) {
            if let (Some(formal), Some(actual)) = (formal.as_type(), actual.as_type())
                && let ty::Param(param) = formal.kind()
            {
                substitutions.insert(param.index, actual);
            }
        }
        for (clause, _) in tcx.explicit_clauses_of(imp).clauses {
            match clause.kind().skip_binder() {
                ty::ClauseKind::Trait(pred) => {
                    if pred.polarity != ty::ClausePolarity::Positive {
                        return false;
                    }
                    let bound = pred.trait_ref.def_id;
                    if tcx.lang_items().sized_trait() == Some(bound) || tcx.trait_is_auto(bound) {
                        continue;
                    }
                    let ty::Param(param) = pred.trait_ref.self_ty().kind() else {
                        return false;
                    };
                    let Some(actual) = substitutions.get(&param.index).copied() else {
                        return false;
                    };
                    let object_forward = match actual.kind() {
                        ty::Ref(_, object, hir::Mutability::Mut) => {
                            crate::types::dynamic(*object).is_some_and(|principal| {
                                self.program.functions[&self.key].object_names.contains_key(&principal)
                                    && trait_includes(tcx, principal, bound)
                            })
                        }
                        _ => false,
                    };
                    if object_forward {
                        continue;
                    }
                    if self.program.concrete_local_witness(bound, actual).is_none() {
                        return false;
                    }
                }
                ty::ClauseKind::ConstArgHasType(..)
                | ty::ClauseKind::RegionOutlives(..)
                | ty::ClauseKind::TypeOutlives(..) => {}
                _ => return false,
            }
        }
        true
    }

    pub(super) fn lower_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        capture: bool,
        site_override: Option<ty::GenericArgsRef<'tcx>>,
        payload: &[&str],
    ) -> Code {
        let site = site_override.unwrap_or_else(|| self.check.node_args(e.hir_id));
        let tcx = self.tcx;
        // A value-returning trait operation cannot express a reborrow.
        // Only a statically resolved binding can preserve its provenance.
        if self.program.functions.get(&Key::original(method)).is_some_and(|f| f.wrapper_reborrow || f.cursor_fields.is_some()) {
            return Err("loan wrapper requires a resolved receiver".into());
        }
        let snapshot_conversion = self.snapshot_slice_conversions.contains(&e.hir_id);
        if !capture && site_override.is_none()
            && let [receiver] = args
            && let Some((owner, element)) = self.option_slice_types(e, hir::Mutability::Not)
        {
            let name = "BaOptionSlice";
            if self.iterator_methods.iter().any(|other| {
                other.name == name && other.owner == owner && other.arguments[0] != element
            }) {
                return Err("ambiguous associated slice target".into());
            }
            let source = self.expr(receiver)?;
            self.iterator_methods.push(IteratorMethod {
                kind: IteratorMethodKind::OptionSlice,
                owner,
                name: name.into(),
                arguments: vec![element],
            });
            return Ok(format!("{name}.as_ref({source})"));
        }
        // The receiver itself can be an anonymous projection when calls
        // are chained. Check it before deriving witness parameter names.
        if site.types().any(|arg| crate::types::contains_opaque_trait_return(tcx, arg)) {
            return Err("opaque trait method return".into());
        }
        // Local trait implementations can observe the Rust caller, but their
        // generated witness operations have no parameter for its location.
        // Dependency operations use the external provider's own contract.
        if method.is_local() && track_caller(tcx, method) {
            return Err("track_caller trait operation".into());
        }
        if tr.is_local() && payload.is_empty() && args.first().is_some_and(|arg| {
            crate::program::mutable_object_field(&self.check, arg).is_some()
        }) {
            return self.static_object(e, tr, method, site, args, capture);
        }
        if let Some(name) = self.program.functions[&self.key].shared_methods.get(&(method, site)) {
            let [receiver, input] = args else {
                return Err("shared method arguments".into());
            };
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, data) = input.kind else {
                return Err("shared method input".into());
            };
            if !self.local_field_place(receiver)
                || !self.local_field_place(data)
                || self.check.expr_ty(receiver) != site.type_at(0)
                || !self.check.expr_adjustments(data).is_empty()
                || [*receiver, *input].iter().any(|place| {
                    self.check.expr_adjustments(place).iter().any(|adjustment| {
                        !matches!(adjustment.kind,
                            Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_))
                    })
                })
                || self.program.types.borrowed(self.check.expr_ty(e))
            {
                return Err("shared method reborrow".into());
            }
            let receiver = self.expr(receiver)?;
            let data = self.expr(data)?;
            return Ok(format!("{name}.invoke({receiver}, {data})"));
        }
        // A default method no local impl overrides can usually call the
        // extracted free function directly. Copied-callback defaults instead
        // need a witness operation: their implementations may override the
        // method, and the witness selects that override or the default body.
        let method_generics = tcx.generics_of(method);
        let method_own_generics = method_generics.own_params.iter().any(|param| {
            matches!(
                param.kind,
                ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
            )
        });
        let projection_self = site
            .iter()
            .find_map(|arg| arg.as_type())
            .is_some_and(|ty| matches!(ty.peel_refs().kind(), ty::Alias(..)));
        if method_own_generics
            && !capture
            && !tcx.defaultness(method).has_value()
            && let Some(call) = self.borrowed_iterator_method(tr, method, args, site, None)
        {
            return call;
        }
        if method_own_generics
            && tr.is_local()
            && tcx.defaultness(method).has_value()
            && (!projection_self || self.blanket_iterator_default(tr, site.type_at(0)))
            && !self
                .program
                .functions
                .get(&Key::original(method))
                .is_some_and(|function| function.copied_callback.is_some())
            && self
                .program
                .types
                .all_trait_impls
                .get(&tr)
                .into_iter()
                .flatten()
                .all(|&imp| !tcx.impl_item_implementor_ids(imp).contains_key(&method))
        {
            if projection_self {
                self.propagated_refs
                    .borrow_mut()
                    .push(ty::TraitRef::from_assoc(tcx, tr, site));
            }
            let key = self.call_key(method, site)?;
            let start = self.calls.len();
            let code = self.invoke_instantiated(key, args, None, Some(site), None, None)?;
            if !capture || (self.calls.len() == start && !code.ends_with('?')) {
                return Ok(code);
            }
            let captured = self.capture_invocation(start, code)?;
            if !self.channel_capture(start) {
                return Ok(captured);
            }
            let result_ty = self.ty(self.check.expr_ty(e))?;
            return self.normalize_capture(captured, result_ty);
        }
        if method_own_generics && tr.is_local()
            && tcx.defaultness(method).has_value()
            && ((capture && (self.program.functions[&self.key].state_input
                    || self.program.functions[&self.key].state_output
                    || self.direct_loan_method()))
                || ((capture || self.result_exits.contains(&e.hir_id))
                    && self.default_state_dispatch(tr, site)))
        {
            let code = self.state_method(tr, method, site, args)?;
            if !capture {
                self.std_results.insert(e.hir_id);
            }
            return Ok(code);
        }
        let mut owner = tr;
        if capture && !tr.is_local() && method_own_generics && self.program.functions[&self.key].state_mut {
            return self.loan_operation(e, method, site, args);
        }
        if !tr.is_local() && method_own_generics
            && ((self.direct_loan_method() && (capture || self.result_exits.contains(&e.hir_id)))
                || self.local_loan(e, args))
        {
            let code = self.loan_operation(e, method, site, args)?;
            self.std_results.insert(e.hir_id);
            return Ok(code);
        }
        let mut projection = None;
        let mut projection_parameter = None;
        let mut projection_implementor = None;
        let mut projection_type = None;
        let mut projection_outer_type = None;
        let method_has_receiver = tcx
            .opt_associated_item(method)
            .is_some_and(|item| item.is_method());
        // A bound on I::IntoIter may itself take caller type parameters.
        // Attach that bound to the synthetic iterator parameter and dispatch
        // through its own witness, so these parameters remain in scope.
        let projected_bound = if tr.is_local()
            && method_has_receiver
            && !method_own_generics
            && self.program.types.encodes_trait_type_parameters(tr)
            && crate::types::associated_types(tcx, tr).is_empty()
            && projected_into_iter(tcx, site.type_at(0))
            && site.len() > 1
            && site.iter().skip(1).all(|arg| {
                arg.as_type().is_some_and(|ty| matches!(ty.kind(), ty::Param(_)))
            })
        {
            tcx.param_env(self.id).caller_bounds().find_map(|clause| {
                let bound = clause.as_trait_clause()?.skip_binder().trait_ref;
                (bound.def_id == tr && bound.args == site).then_some(bound)
            })
        } else {
            None
        };
        if let Some(bound) = projected_bound {
            self.propagated_refs.borrow_mut().push(bound);
        }
        let direct_bound = if site.len() == 1
            && let Some(term) = self.program.functions[&self.key].callback_projection
            && site[0].as_type() == Some(term)
            && !method_has_receiver
            && tcx.fn_sig(method).instantiate_identity().skip_binder().output().is_param(0)
            && self.trait_bound_proven(tr, term)
        {
            Some((self.ty(term)?, ty::TraitRef::new(tcx, tr, [term])))
        } else if tcx.is_diagnostic_item(rustc_span::sym::default_fn, method) {
            self.exact_projection_bound(tr, site)
        } else {
            self.projected_conversion_bound(tr, method, site)
        };
        let mut direct_projection_implementor = None;
        // A constructor returning a shared Self from its component slice
        // can use the intermediate type's own trait row when the caller
        // immediately copies it. Both associated types are named parameters.
        if !method_has_receiver && !method_own_generics && tr.is_local()
            && site.len() == 1 && self.projected_receiver(site.type_at(0))
            && let [component] = crate::types::associated_types(tcx, tr).as_slice()
            && let [arg] = args
            && let ty::Ref(_, input, hir::Mutability::Not) = *self.check.expr_ty_adjusted(arg).kind()
            && let ty::Slice(scalar) = *input.kind()
            && let ty::Alias(_, part) = scalar.kind()
            && matches!(part.kind, ty::AliasTyKind::Projection { def_id } if def_id == *component)
            && part.args.type_at(0) == site.type_at(0)
            && let Some((_, name)) = self.program.functions[&self.key].nested_projections.get(&scalar)
            && matches!(*self.check.expr_ty(e).kind(), ty::Ref(_, t, hir::Mutability::Not) if t == site.type_at(0))
            && let hir::Node::Expr(parent) = tcx.parent_hir_node(e.hir_id)
            && matches!(parent.kind, E::Unary(hir::UnOp::Deref, src) if src.hir_id == e.hir_id)
            && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), site.type_at(0))
            && let Ok(projected) = self.ty(site.type_at(0))
            && self.program.functions[&self.key].generics.iter().any(|g| {
                g.split_once(':').is_some_and(|(parameter, bounds)| parameter.trim() == projected
                    && bounds.split('+').any(|b| b.trim() == format!("{}<{name}>", trait_name(tcx, tr))))
            })
        {
            direct_projection_implementor = Some(projected);
        }
        let projection_receiver = args
            .first()
            .map(|receiver| self.check.expr_ty(receiver).peel_refs())
            .or_else(|| (!payload.is_empty()).then(|| site.type_at(0).peel_refs()));
        if method_has_receiver
            && direct_bound.is_none()
            && projected_bound.is_none()
            && let Some(receiver_ty) = projection_receiver
            && let ty::Alias(_, alias) = receiver_ty.kind()
            && let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
            && let ty::Param(param) = alias.args.type_at(0).kind()
        {
            if tcx.is_impl_trait_in_trait(assoc) {
                return Err("opaque trait method return".into());
            }
            let outer = tcx.parent(assoc);
            let function = &self.program.functions[&self.key];
            if tcx.def_kind(outer) == hir::def::DefKind::Trait
                && (function.traits.contains(&(outer, param.index))
                    || (param.name == rustc_span::kw::SelfUpper
                        && tcx.trait_of_assoc(self.id) == Some(outer)))
            {
                let name =
                    projection_name(tcx, projection_owner_name(param.name, param.index), assoc);
                if function.projections.contains(&name) {
                    let implementor_ty = Ty::new_param(tcx, param.index, param.name);
                    let projection_args = tcx.mk_args(&[implementor_ty.into()]);
                    let rigid_alias_eq = |left: Ty<'tcx>, right: Ty<'tcx>| {
                        match (left.kind(), right.kind()) {
                            (ty::Alias(_, left), ty::Alias(_, right)) => {
                                left.kind == right.kind && left.args == right.args
                            }
                            _ => left == right,
                        }
                    };
                    let direct_projection_bound = !payload.is_empty()
                        && ty::GenericArgs::identity_for_item(tcx, assoc).len() == 1
                        && tcx.explicit_item_bounds(assoc).iter_instantiated_copied(
                            tcx,
                            projection_args,
                        ).any(|clause| {
                            let Some(bound) = clause.skip_norm_wip().0.as_trait_clause() else {
                                return false;
                            };
                            let bound = bound.skip_binder();
                            let args = bound.trait_ref.args;
                            bound.def_id() == tr
                                && args.len() == tcx.generics_of(tr).count()
                                && args.iter().zip(site.iter()).all(|(bound, actual)| {
                                    match (bound.as_type(), actual.as_type()) {
                                        (Some(bound), Some(actual)) => {
                                            rigid_alias_eq(bound, actual)
                                        }
                                        _ => bound == actual,
                                    }
                                })
                        })
                        && {
                            let witness = crate::types::trait_name(tcx, tr);
                            function.generics.iter().any(|generic| {
                                let Some((generic_name, bounds)) = generic.split_once(':') else {
                                    return false;
                                };
                                generic_name.trim() == name
                                    && bounds.split('+').any(|bound| {
                                        let bound = bound.trim();
                                        bound == witness
                                            || bound.strip_prefix(&witness).is_some_and(|rest| {
                                                rest.trim_start().starts_with('<')
                                            })
                                    })
                            })
                        };
                    if direct_projection_bound {
                        direct_projection_implementor = Some(name);
                    } else {
                        projection_type = Some(receiver_ty);
                        projection_outer_type = Some(alias.args.type_at(0));
                        owner = outer;
                        projection = Some(assoc);
                        projection_parameter = Some(projection_name(tcx, "Self", assoc));
                        projection_implementor = Some(type_param_name(param.name, param.index));
                    }
                }
            }
        }
        let parents = tcx.generics_of(tr).count();
        if projection.is_none() && direct_bound.is_none()
            && (method_has_receiver || direct_projection_implementor.is_none())
        {
            let function = &self.program.functions[&self.key];
            // R: Transform<I::Item> dispatches on R. Its trait parameters
            // are already carried by R's bound. Scanning I::Item here
            // would issue the operation on I's witness instead.
            let direct_receiver = method_has_receiver
                && tr.is_local()
                && self.program.types.encodes_trait_type_parameters(tr)
                && matches!(
                    site.type_at(0).kind(),
                    ty::Param(p) if function.traits.contains(&(tr, p.index))
                )
                && tcx.param_env(self.id).caller_bounds().any(|clause| {
                    clause.as_trait_clause().is_some_and(|bound| {
                        let bound = bound.skip_binder();
                        bound.def_id() == tr
                            && bound.trait_ref.args.iter().eq(site.iter().take(parents))
                    })
                });
            // Exact projection receivers are recognized above. For methods
            // with a receiver, do not reinterpret the operation as a method
            // of an associated type merely because that associated type is
            // nested inside the receiver's implementor (for example inside
            // ImageBuffer<P, Vec<P::Subpixel>>). Static operations still scan
            // the implementing type because they have no exact receiver.
            // An encoded trait argument (e.g. Map<I::Item>) is already
            // part of the bound on the implementing parameter. Dispatch
            // through that witness, not through the trait defining Item.
            let skip = if direct_receiver {
                parents
            } else if tr.is_local()
                && let Some(receiver) = site.first().and_then(|arg| arg.as_type())
                && let ty::Param(param) = receiver.kind()
                && function.traits.contains(&(tr, param.index))
                && self.program.types.encodes_trait_type_parameters(tr)
            {
                tcx.generics_of(tr).count()
            } else {
                usize::from(method_has_receiver)
            };
            let site_types = site.iter().skip(skip).filter_map(|arg| arg.as_type());
            'site_args: for arg in site_types {
                if matches!(arg.peel_refs().kind(), ty::Closure(..)) {
                    continue;
                }
                for part in arg.walk().filter_map(|arg| arg.as_type()) {
                    let ty::Alias(_, alias) = part.peel_refs().kind() else {
                        continue;
                    };
                    let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                        continue;
                    };
                    let ty::Param(param) = alias.args.type_at(0).kind() else {
                        continue;
                    };
                    let outer = tcx.parent(assoc);
                    if tcx.def_kind(outer) != hir::def::DefKind::Trait
                        || !(function.traits.contains(&(outer, param.index))
                            || (param.name == rustc_span::kw::SelfUpper
                                && tcx.trait_of_assoc(self.id) == Some(outer)))
                    {
                        continue;
                    }
                    let name =
                        projection_name(tcx, projection_owner_name(param.name, param.index), assoc);
                    if !function.projections.contains(&name) {
                        continue;
                    }
                    projection_type = Some(part.peel_refs());
                    projection_outer_type = Some(alias.args.type_at(0));
                    owner = outer;
                    projection = Some(assoc);
                    projection_parameter = Some(projection_name(tcx, "Self", assoc));
                    projection_implementor = Some(type_param_name(param.name, param.index));
                    break 'site_args;
                }
            }
        }
        let projected_from = projection
            .and_then(|assoc| projected_from_source(&self.program.types, tr, site, assoc));
        let implementor = site
            .iter()
            .find_map(|arg| arg.as_type())
            .map(|ty| ty.peel_refs());
        let identity = ty::GenericArgs::identity_for_item(tcx, method);
        // The witness for a static generic operation uses Self for its
        // outer owner. Reusing the projected implementor as the method's
        // type argument would collide with the owner-to-projection row.
        if !method_has_receiver
            && let Some(projected) = projection_type
            && implementor == Some(projected)
            && site.iter().skip(parents).any(|arg| arg.as_type() == Some(projected))
        {
            return Err("ambiguous projected operation argument".into());
        }
        let projection_from = if tcx.is_diagnostic_item(rustc_span::sym::From, tr)
            && let Some(target) = projection_type
            && implementor == Some(target)
        {
            projection_from_parameter(&self.program.types, owner, target, site.type_at(1))
        } else {
            None
        };
        if tcx.is_diagnostic_item(rustc_span::sym::AsRef, owner)
            && let Some(target) = site.get(1).and_then(|arg| arg.as_type())
            && matches!(target.kind(), ty::Slice(_))
            && crate::types::asref_slice_target(tcx, owner, site).is_none()
        {
            return Err("unsupported AsRef slice target".into());
        }
        let parametric_asref = crate::types::asref_slice_target(tcx, owner, site)
            .is_some_and(|target| target.has_non_region_param());
        let encode_trait_parameters = self.program.types.encodes_trait_type_parameters(tr)
            || parametric_asref;
        let formal_trait_parameter = |index: usize| {
            owner == tr
                && encode_trait_parameters
                && index < parents
                && index != 0
                && identity.get(index).is_some_and(|arg| {
                    arg.as_type().is_some_and(|ty| {
                        matches!(ty.kind(), ty::Param(param) if param.name != rustc_span::kw::SelfUpper)
                    }) || arg.as_const().is_some_and(|value| {
                        matches!(value.kind(), ty::ConstKind::Param(_))
                    })
                })
        };
        let mixed = tcx.mk_args_from_iter(identity.iter().enumerate().map(|(index, arg)| {
            let actual = site.get(index).copied().unwrap_or(arg);
            if formal_trait_parameter(index) {
                arg
            } else {
                actual
            }
        }));
        let sig = tcx
            .fn_sig(method)
            .instantiate(tcx, mixed)
            .skip_normalization();
        let sig = tcx.instantiate_bound_regions_with_erased(sig);
        let declaration_mixed = tcx.mk_args_from_iter(identity.iter().enumerate().map(
            |(index, arg)| {
                let actual = site.get(index).copied().unwrap_or(arg);
                if index == 0 || formal_trait_parameter(index) { arg } else { actual }
            },
        ));
        let declaration_sig = tcx
            .fn_sig(method)
            .instantiate(tcx, declaration_mixed)
            .skip_normalization();
        let declaration_sig = tcx.instantiate_bound_regions_with_erased(declaration_sig);
        // The witness cannot name the hidden return type, including when
        // it is nested inside another type or the caller discards it.
        if crate::types::contains_opaque_trait_return(tcx, declaration_sig.output()) {
            return Err("opaque trait method return".into());
        }
        let trait_args = if owner == tr && encode_trait_parameters {
            site.iter()
                .take(parents)
                .skip(1)
                .chain(identity.iter().take(parents).skip(1))
                .filter_map(|arg| arg.as_type())
                .map(|ty| ty.peel_refs())
                .collect::<Vec<_>>()
        } else {
            Vec::new()
        };
        // A fold accumulator can mention the caller's T when rustc proves
        // I::Item = T. Use the witness owner's Item for both the parameter
        // and the result, including when the receiver is I::IntoIter.
        let item_binding = if tcx.is_lang_item(tr, crate::LangItem::Iterator)
            && tcx.item_name(method).as_str() == "fold"
            && (owner == tr || tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner))
            && let Some(receiver) = projection_outer_type.or(implementor)
            && matches!(receiver.kind(), ty::Param(_))
            && let Some(item) = crate::types::associated_types(tcx, owner)
                .into_iter()
                .find(|&id| tcx.item_name(id).as_str() == "Item")
            && let Ok(param) = tcx.try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(tcx, self.id),
                ty::Unnormalized::new_wip(Ty::new_projection(
                    tcx, ty::IsRigid::No, item, [receiver],
                )),
            )
            && matches!(param.kind(), ty::Param(_))
            && param != receiver
        {
            let projected = Ty::new_projection(tcx, ty::IsRigid::No, item, [tcx.types.self_param]);
            Some((param, projected))
        } else {
            None
        };
        let representable_method_arg = |ty: Ty<'tcx>| {
            representable_method_ty(
                tcx,
                owner,
                implementor,
                projection_outer_type,
                projection_type,
                &trait_args,
                ty,
                false,
                item_binding.map(|(param, _)| param),
            )
        };
        let fold_projection_params = |ty: Ty<'tcx>| {
            let Some((param, projected)) = item_binding else {
                return ty;
            };
            ty.fold_with(&mut ty::BottomUpFolder {
                tcx,
                ty_op: |inner| if inner == param { projected } else { inner },
                lt_op: |region| region,
                ct_op: |constant| constant,
            })
        };
        let contains_projected_context = |ty: Ty<'tcx>| {
            ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
                let part = part.peel_refs();
                if implementor.is_some_and(|implementor| part == implementor)
                    || projection_outer_type.is_some_and(|outer| part == outer.peel_refs())
                    || projection_type.is_some_and(|projection| part == projection)
                {
                    return true;
                }
                let ty::Alias(_, alias) = part.kind() else {
                    return false;
                };
                let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                    return false;
                };
                trait_includes(tcx, owner, tcx.parent(assoc))
            })
        };
        let forwarded = self.program.functions[&self.key].copied_callback == Some(method)
            && owner == tr
            && site.first().and_then(|arg| arg.as_type()) == Some(tcx.types.self_param);
        let callable_parameter = |ty: Ty<'tcx>| {
            matches!(ty.kind(), ty::Param(param)
                if self.program.functions[&self.key].callables.contains_key(&param.index))
        };
        let identity_sig = tcx.instantiate_bound_regions_with_erased(
            tcx.fn_sig(method).instantiate_identity().skip_normalization(),
        );
        // The projected pair can reuse the forwarding ABI only when the
        // trait requires Copy inputs and outputs of the same projection.
        let copied_pair = self.copied_capture.is_some();
        if copied_pair && (owner != tr || !callback_bounds(tcx, method, owner, identity_sig.inputs())) {
            return Err("unproven projected callbacks".into());
        }
        // A formal by-value T instantiated with &'a I::Item is a shared
        // read of the item. Keep it distinct from the owned operation.
        let shared_input = if tr == owner
            && let Some(receiver) = implementor
            && let Some(input) = site.get(1).and_then(|arg| arg.as_type())
            && let ty::Ref(_, item, hir::Mutability::Not) = *input.kind()
            && let Some(output) =
                crate::program::shared_item_argument(tcx, self.id, tr, receiver, item)
        {
            if !matches!(receiver.kind(), ty::Param(param)
                if self.program.functions[&self.key].traits.contains(&(tr, param.index)))
                || !self.program.types.encodes_trait_type_parameters(tr)
                || !method_has_receiver
                || method_own_generics
                || !matches!(identity_sig.inputs(), [_, arg] if *arg == identity.type_at(1))
                || !matches!(identity_sig.output().kind(), ty::Alias(_, alias)
                    if alias.kind == (ty::AliasTyKind::Projection { def_id: output }))
            {
                return Err("unsupported shared item operation".into());
            }
            true
        } else {
            false
        };
        let formal_callback_input = |index: usize| {
            identity
                .get(index)
                .and_then(|arg| arg.as_type())
                .and_then(|ty| match ty.kind() {
                    ty::Param(param) => Some(param),
                    _ => None,
                })
                .is_some_and(|formal| {
                    identity_sig.inputs().iter().any(|input| {
                        matches!(input.kind(), ty::Param(param) if param.index == formal.index)
                    })
                })
        };
        let stateless_closure_parameter = |index: usize, ty: Ty<'tcx>| {
            if !formal_callback_input(index) {
                return false;
            }
            // A captureless closure has no object state whose FnMut effects
            // could be lost when it is represented as a Blood function value.
            // Immutable data captures are also duplication-inert. Keep mutable
            // captures and borrowed or non-Copy results conservative: the
            // operation ABI cannot express their ownership or provenance.
            let ty::Closure(def_id, closure_args) = ty.kind() else {
                return false;
            };
            {
                let output = closure_args.as_closure().sig().skip_binder().output();
                if self.program.types.borrowed(output)
                    || !self.program.types.is_copy(output.peel_refs())
                {
                    return false;
                }
            }
            if self.copied_capture == Some(*def_id) || closure_args.as_closure().upvar_tys().is_empty() {
                return true;
            }
            let Some(local_def_id) = def_id.as_local() else {
                return false;
            };
            args.iter().any(|arg| {
                matches!(arg.kind, E::Closure(closure) if closure.def_id == local_def_id)
            }) && tcx.closure_captures(local_def_id).iter().all(|capture| {
                if super::calls::generic_owner_loan(capture) {
                    return true;
                }
                if !capture.place.projections.is_empty()
                    || capture.place.base_ty.has_non_region_param()
                {
                    return false;
                }
                match capture.info.capture_kind {
                    ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable) => {
                        self.program.types.cloneable_data(capture.place.base_ty)
                            && !self
                                .program
                                .types
                                .handwritten_clone_data(capture.place.base_ty)
                    }
                    ty::UpvarCapture::ByValue => {
                        tcx.type_is_copy_modulo_regions(
                            ty::TypingEnv::post_analysis(tcx, self.id),
                            capture.place.base_ty,
                        ) && self
                            .program
                            .types
                            .snapshot_cloneable_data(capture.place.base_ty)
                    }
                    _ => false,
                }
            })
        };
        if !forwarded
            && site
                .iter()
                .enumerate()
                .skip(parents)
                .filter_map(|(index, arg)| arg.as_type().map(|ty| (index, ty)))
                .any(|(index, ty)| {
                    !representable_method_arg(ty)
                        && !callable_parameter(ty)
                        && !stateless_closure_parameter(index, ty)
                })
        {
            if owner == tr && projection.is_none() && site_override.is_none()
                && let Some(call) = self.visitor_operation(method, args, e, capture)
            {
                return Ok(call);
            }
            return Err("generic trait operation".into());
        }
        if sig.inputs().len() != args.len() + payload.len() {
            return Err("unsupported trait operation".into());
        }
        // Keep the unsafe ABI confined to a closed trait with a by-value
        // receiver and one byte writer. A downstream impl could retain the
        // address or observe aliases that are absent in the Blood view.
        let raw_writer = sig.safety().is_unsafe()
            && tr.is_local()
            && !tcx
                .effective_visibilities(())
                .is_exported(tr.expect_local())
            && matches!(declaration_sig.inputs(), [receiver, dest]
                if *receiver == tcx.types.self_param
                    && matches!(dest.kind(), ty::RawPtr(byte, hir::Mutability::Mut)
                        if *byte == tcx.types.u8))
            && sig.output().is_usize();
        // An unsafe caller contract does not change the meaning of inputs on
        // which Rust is defined. Once the operation ABI is representable and
        // mutable arguments use the ordinary writeback rules, the same virtual
        // operation is sound; inputs violating the unsafe contract are already
        // Rust UB and may become Blood traps. Raw-memory operations remain
        // limited to the closed byte writer above.
        let this = tcx.types.self_param;
        let shared = |arg| {
            matches!(
                self.check.expr_ty_adjusted(arg).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        };
        for (index, (&arg, &ty)) in args.iter().zip(sig.inputs()).enumerate() {
            if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                && shared(arg)
                && let Some(root) = self.place_root(arg)
                && args.iter().enumerate().any(|(i, other)| {
                    i != index && shared(other) && self.place_root(other) == Some(root)
                })
            {
                return Err("aliased mutable trait argument".into());
            }
        }
        let mut params = Vec::new();
        let mut values = Vec::new();
        let mut input_self = false;
        for (index, payload) in payload.iter().copied().enumerate() {
            let input = declaration_sig.inputs()[index];
            if crate::types::shared_slice(input)
                || matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Not))
            {
                let mapped = if input.peel_refs() == this {
                    projection_parameter.clone().unwrap_or_else(|| "Self".into())
                } else {
                    self.program.types.in_trait(tr, |types| types.signature_type(input))?
                };
                params.push(format!("arg{index}: {mapped}"));
                values.push(payload.to_owned());
            } else {
                let mapped = self.program.types.signature_type(input)?;
                params.push(format!("move arg{index}: {mapped}"));
                let instantiated = tcx.instantiate_bound_regions_with_erased(
                    tcx.fn_sig(method).instantiate(tcx, site).skip_normalization(),
                );
                let input_ty = instantiated.inputs()[index];
                if matches!(input_ty.kind(), ty::Param(_))
                    && tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(tcx, self.id),
                        input_ty,
                    )
                {
                    let copy = tcx.lang_items().copy_trait().ok_or("Copy trait")?;
                    self.propagated_refs
                        .borrow_mut()
                        .push(ty::TraitRef::new(tcx, copy, [input_ty]));
                    let witness = crate::types::trait_name(tcx, copy);
                    values.push(format!("move {witness}.copy_value({payload})"));
                } else {
                    values.push(format!("move {payload}"));
                }
            }
        }
        if self.overwritten_argument(args) {
            return Err("argument changed by a later argument".into());
        }
        let mut lowered: Vec<Option<String>> = vec![None; args.len()];
        let mut copied_elements = HashSet::new();
        let mut receiver_binding = None;
        let mut range_bounds = Vec::new();
        let owned_prefix = args.len() == 1 && self.program.functions[&self.key].field_slice.as_ref()
            .is_some_and(|view| view.owned_prefix() && view.borrow == args[0].hir_id);
        if let Some(write) = &self.program.functions[&self.key].reference_write
            && write.site == e.hir_id && write.owner == tr && site_override.is_none()
        {
            let holder = &self.program.functions[&self.key].params[0].0;
            receiver_binding = Some(format!("assert {holder}.{}.len() == 1", write.field));
            projection_implementor = Some(write.target.clone());
            lowered[0] = Some(format!("{holder}.{}[0]", write.field));
        } else if site_override.is_none()
            && let Some((reader, target)) = self.projected_deref_read(e)
            && reader == tr
        {
            let view = self
                .param_deref_witness(e, args[0])?
                .ok_or("missing deref witness")?;
            let name = self.unique_local(format!("baView{}", e.hir_id.local_id.as_u32()));
            let target = self.ty(target)?;
            receiver_binding = Some(format!("let {name}: view {target} = {view}"));
            projection_implementor = Some(target);
            lowered[0] = Some(name);
        }
        let compound_assign =
            receiver_binding.is_none() && tcx.item_name(method).as_str().ends_with("_assign");
        let mut byte_buffer_args = Vec::new();
        if compound_assign && args.len() == 2 {
            lowered[1] = Some(self.direct_value(args[1])?);
            lowered[0] = Some(self.direct_value(args[0])?);
        } else {
            for (index, arg) in args
                .iter()
                .enumerate()
                .skip(usize::from(receiver_binding.is_some()))
            {
                let mut function_arg: &'tcx Expr<'tcx> = *arg;
                while let E::Use(inner, _) | E::DropTemps(inner) = function_arg.kind {
                    function_arg = inner;
                }
                lowered[index] = Some(if index == 0
                    && self.program.functions[&self.key].boxed_receiver == Some(arg.hir_id)
                {
                    self.program.functions[&self.key].params[0].0.clone()
                } else if payload.is_empty()
                    && !sig.inputs()[index].is_ref()
                    && let Some(value) = self.projected_slice_index(arg, None)?
                {
                    // The index witness already returned an owned copy.
                    // Dispatching Clone here would add observable Rust effects.
                    copied_elements.insert(index);
                    value
                } else if raw_writer && index == 1 {
                    let source = self
                        .byte_raw_pointer_source(arg, hir::Mutability::Mut)
                        .ok_or("raw byte buffer provenance")?;
                    let base = self.expr(source)?;
                    format!("({base})[..]")
                } else if owned_prefix {
                    self.owned_prefix_place(arg, &mut range_bounds)?
                } else if let Some(alias) = self.mutable_range_alias(arg)
                    && matches!(declaration_sig.inputs()[index].kind(),
                        ty::Ref(_, slice, hir::Mutability::Mut) if slice.is_slice())
                {
                    // A bound can read the owner's length. Evaluate the
                    // disjoint range before borrowing the owner exclusively.
                    let n = arg.hir_id.local_id.as_u32();
                    let start = self.unique_local(format!("baStart{n}"));
                    let end = self.unique_local(format!("baEnd{n}"));
                    range_bounds.push(format!("let {start}: u64 = {}", alias.start));
                    range_bounds.push(format!("let {end}: u64 = {}", alias.end));
                    format!("{}[{start}..{end}]", alias.base)
                } else if let Some(assoc) = self.byte_buffer_projection(self.check.expr_ty(arg)) {
                    let formal = declaration_sig.inputs()[index];
                    if self.byte_buffer_projection(formal) != Some(assoc)
                        || !matches!(formal.peel_refs().kind(), ty::Alias(_, alias)
                            if alias.args.type_at(0) == this)
                        || tcx.parent(assoc) != owner
                    {
                        return Err("unrelated associated buffer".into());
                    }
                    byte_buffer_args.push((index, assoc));
                    self.byte_buffer_cast_arg(arg)?
                } else if let E::Closure(closure) = function_arg.kind && copied_pair {
                    if self.copied_capture == Some(closure.def_id.to_def_id()) {
                        self.function_value(function_arg, Some(&[false]))?
                    } else {
                        // A literal returning a borrowed generic argument is
                        // rejected by Blood. The named Copy function can
                        // return the same value without lending its argument.
                        let input = self.tcx.hir_body(closure.body).params[0].pat;
                        let ty = self.ty(self.check.pat_ty(input))?;
                        self.program.types.witness_declarations.borrow_mut().insert(
                            "baCopyIdentity".into(),
                            "priv fn baCopyIdentity<T: Copy>(item: T) -> T { item }".into(),
                        );
                        format!("baCopyIdentity<{ty}>")
                    }
                } else if let E::Closure(closure) = function_arg.kind {
                    // The operation's callback ABI consumes by-value inputs,
                    // including concrete Copy items and generic Copy projections.
                    let moves: Vec<_> = tcx
                        .hir_body(closure.body)
                        .params
                        .iter()
                        .map(|param| !self.check.pat_ty(param.pat).is_ref())
                        .collect();
                    self.function_value(function_arg, Some(&moves))?
                } else {
                    self.direct_value(arg)?
                });
            }
        }
        // A trait's formal type parameter can have the same name and index
        // as the caller's implementing type, but it belongs to another binder.
        let formal_input = |ty: Ty<'tcx>| {
            matches!(ty.kind(), ty::Param(p) if formal_trait_parameter(p.index as usize)
                && identity.type_at(p.index as usize) == ty)
        };
        let implementor_is_contextual_self = implementor.is_some_and(|implementor| {
            projection_type.is_none()
                || projection_type.is_some_and(|projection| projection == implementor)
                || projection_outer_type.is_some_and(|outer| outer.peel_refs() == implementor)
        });
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let normalize = |ty: Ty<'tcx>| {
            tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(ty))
                .unwrap_or(ty)
        };
        let owner_projection = |ty: Ty<'tcx>| {
            if let ty::Alias(_, alias) = ty.peel_refs().kind()
                && let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                && trait_includes(tcx, owner, tcx.parent(assoc))
                && (implementor
                    .is_some_and(|implementor| alias.args.type_at(0).peel_refs() == implementor)
                    || matches!(alias.args.type_at(0).peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper))
            {
                return Some(projection_name(tcx, "Self", assoc));
            }
            None
        };
        // Keep an associated type symbolic when this caller fixes it to a
        // concrete type: other callers of the same operation may not.
        let operand_type = |ty: Ty<'tcx>| {
            let normal = normalize(ty);
            if owner_projection(ty).is_some() && !normal.has_non_region_param() {
                ty
            } else {
                normal
            }
        };
        let mut nested = None;
        for (index, (&arg, (&actual_ty, &declaration_ty))) in args
            .iter()
            .zip(sig.inputs().iter().zip(declaration_sig.inputs()))
            .enumerate()
        {
            let raw_ty = if owner == tr
                && iterator_related_trait(tcx, owner)
                && has_owner_projection(tcx, owner, implementor, actual_ty)
            {
                declaration_ty
            } else {
                actual_ty
            };
            if let Some(text) = self.closure_operation_type(
                tr,
                owner,
                implementor,
                projection_outer_type,
                projection_type,
                projection_parameter.as_deref(),
                raw_ty,
                &mut nested,
            ) {
                params.push(format!("arg{index}: {text}"));
                values.push(lowered[index].take().unwrap());
                continue;
            }
            if let ty::Param(param) = raw_ty.kind()
                && let Some(callback) = self.program.functions[&self.key]
                    .callables
                    .get(&param.index)
            {
                let mut text = callback.text.clone();
                if let Some(ty::Param(implementor_param)) = implementor.map(|ty| ty.kind()) {
                    for (caller, (source_owner, source_param, assoc)) in
                        &self.program.functions[&self.key].projection_sources
                    {
                        if *source_param == implementor_param.index
                            && trait_includes(tcx, owner, *source_owner)
                        {
                            text = replace_type_token(
                                &text,
                                caller,
                                &projection_name(tcx, "Self", *assoc),
                            );
                        }
                    }
                }
                params.push(format!("arg{index}: {text}"));
                values.push(lowered[index].take().unwrap());
                continue;
            }
            let ty = operand_type(raw_ty);
            if raw_writer && index == 1 {
                params.push(format!("mut arg{index}: [Option<u8>]"));
                params.push(format!("baCursor{index}: i64"));
                values.push(format!("mut {}", lowered[index].take().unwrap()));
                values.push("0i64".into());
                continue;
            }
            let byte_buffer_input = byte_buffer_args.iter().any(|&(slot, _)| slot == index);
            if self.byte_buffer_projection(ty).is_some() != byte_buffer_input {
                return Err("associated buffer input".into());
            }
            // An explicit `&mut place` reborrow lowers to the place itself
            // (Blood passes mutable places directly), so it is as much of a
            // place as the plain path: peel the reborrow layers here.
            let mut peeled = arg;
            while let E::MethodCall(_, receiver, [], _) = peeled.kind
                && self.inherited_by_ref(peeled, receiver)
            {
                peeled = receiver;
            }
            loop {
                match peeled.kind {
                    E::AddrOf(_, _, inner) | E::Use(inner, _) | E::DropTemps(inner) => {
                        peeled = inner;
                    }
                    // A built-in mutable-reference dereference is still a
                    // place. Overloaded Deref is a call and stays rejected.
                    E::Unary(hir::UnOp::Deref, inner)
                        if matches!(
                            self.check.expr_ty(inner).kind(),
                            ty::Ref(_, _, hir::Mutability::Mut)
                        ) =>
                    {
                        peeled = inner;
                    }
                    _ => break,
                }
            }
            let place = byte_buffer_input || owned_prefix
                || self.program.functions[&self.key].boxed_receiver == Some(peeled.hir_id)
                || match peeled.kind {
                    E::Path(_) | E::Field(..) => true,
                    // A built-in dereference of a fixed &mut binding (e.g.
                    // an iter_mut item) already denotes its writable place.
                    E::Unary(UnOp::Deref, base) if index == 0 && matches!(e.kind, E::AssignOp(..)) => {
                        matches!(self.check.expr_ty(base).kind(), ty::Ref(_, inner, hir::Mutability::Mut) if !inner.is_ref())
                            && self.local_field_place(base)
                    }
                    // Compound-assignment places are indexed only after their
                    // indices were stabilized in receiver-evaluation order.
                    E::Index(..) if self.loan_receivers.contains_key(&peeled.hir_id) => true,
                    // Direct slices of local storage stay writable. Evaluate
                    // checked bounds last and keep the loan inside the call.
                    E::Index(..) => {
                        let bounded = index + 1 == args.len() && !self.borrowed_ty(sig.output());
                        self.direct_slice_place(peeled, bounded)
                            && matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
                    }
                    _ => false,
                };
            let mut value = lowered[index].clone().unwrap();
            let self_input = implementor_is_contextual_self && !formal_input(declaration_ty.peel_refs())
                && implementor.is_some_and(|implementor| ty.peel_refs() == implementor);
            let mapped = if let Some(source) = &projected_from {
                source.clone()
            } else if let Some(name) = &projection_from {
                name.clone()
            } else if formal_input(declaration_ty.peel_refs()) {
                self.program.types.in_trait(tr, |types| types.signature_type(declaration_ty))?
            } else if byte_buffer_input {

                "[Option<u8>]".into()
            } else if let Some(projection) = owner_projection(ty) {
                projection
            } else if projection_outer_type.is_some_and(|outer| ty.peel_refs() == outer) {
                input_self = true;
                "Self".into()
            } else if projection_type.is_some_and(|projection| ty.peel_refs() == projection) {
                projection_parameter.clone().unwrap()
            } else if projection_parameter.is_some() && ty.peel_refs() == this {
                projection_parameter.clone().unwrap()
            } else if ty.peel_refs() == this || self_input {
                input_self = true;
                "Self".into()
            } else if matches!(ty.peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
            {
                input_self = true;
                "Self".into()
            } else if nested_self(ty, this) {
                if owner != tr {
                    let mapped = self
                        .program
                        .types
                        .in_trait(tr, |types| types.signature_type(ty))?;
                    replace_type_token(&mapped, "BaSelf", "Self")
                } else if self.nested_implementor(ty, implementor) {
                    self.nested_implementor_operation_type(owner, ty, implementor.unwrap())
                        .map_err(|_| "nested Self trait operation".to_string())?
                } else {
                    return Err("nested Self trait operation".into());
                }
            } else if self.nested_implementor(ty, implementor) {
                self.nested_implementor_operation_type(owner, ty, implementor.unwrap())
                    .map_err(|_| "nested Self trait operation".to_string())?
            } else if dynamic(ty).is_some() {
                return Err("generic trait operation argument".into());
            } else if ty.has_non_region_param()
                && representable_method_arg(ty)
                && !contains_projected_context(ty)
            {
                let rendered = fold_projection_params(ty);
                self.program
                    .types
                    .in_trait(tr, |types| types.signature_type(rendered))?
            } else if ty.has_non_region_param() {
                self.projected_operation_type(owner, implementor, ty, true, &mut nested)
                    .map_err(|_| "generic trait operation argument".to_string())?
            } else if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind() {
                if self.program.types.is_partial_view(*inner)
                    && self.program.types.partial_view_snapshot_stable(
                        *inner,
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                    )
                {
                    self.program.types.partial_view_type(*inner)?
                } else if self.program.types.snapshot_cloneable_data(*inner) {
                    self.program.types.signature_type(ty)?
                } else {
                    return Err(format!("unstable snapshot input {inner}"));
                }
            } else {
                self.program.types.signature_type(ty)?
            };
            // By-value operands need one owned ABI: the trait declaration
            // cannot depend on the concrete type a caller happened to choose,
            // even for an ordinary instance method.
            let abi_ty = if self_input || ty.peel_refs() == this {
                implementor.unwrap_or(ty)
            } else {
                ty
            };
            let instantiated_abi = identity
                .iter()
                .take(parents)
                .zip(site.iter())
                .find_map(|(formal, actual)| {
                    let formal = formal.as_type()?;
                    (formal.peel_refs() == abi_ty.peel_refs())
                        .then(|| actual.as_type())
                        .flatten()
                })
                .unwrap_or(abi_ty);
            if instantiated_abi != abi_ty && !instantiated_abi.has_non_region_param() {
                let suffix = match instantiated_abi.peel_refs().kind() {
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
                    ty::Float(ty::FloatTy::F32) => Some("f32"),
                    ty::Float(ty::FloatTy::F64) => Some("f64"),
                    _ => None,
                };
                if let Some(suffix) = suffix
                    && numeric_literal(arg)
                {
                    if value.starts_with("(-") && value.ends_with(')') {
                        value.insert_str(value.len() - 1, suffix);
                    } else {
                        value = format!("{value}{suffix}");
                    }
                }
            }
            let mode = match ty.kind() {
                _ if shared_input && index == 1 => "",
                ty::Ref(_, _, hir::Mutability::Mut) if place => "mut ",
                // Bind the cursor once before evaluating later arguments.
                ty::Ref(_, _, hir::Mutability::Mut)
                    if index == 0
                        && method_has_receiver
                        && receiver_binding.is_none()
                        && site_override.is_none()
                        && !compound_assign
                        && matches!(e.kind, E::MethodCall(..))
                        && self.owned_iterator_receiver(arg, ty, sig.output()) =>
                {
                    let local = self.unique_local(format!("baCursor{}", arg.hir_id.local_id.as_u32()));
                    receiver_binding = Some(format!("let {local} = {value}"));
                    value = local;
                    "mut "
                }
                ty::Ref(_, _, hir::Mutability::Mut) => {
                    return Err("trait operation receiver".into());
                }
                ty::Ref(..) => "",
                // The witness operation is fused across every implementor of
                // the crate, so its convention cannot depend on the operand
                // type of one use site: one operation covers concrete and
                // parameter implementors alike. A by-value input is consumed
                // by the Rust method, so it is always passed owned; for a
                // Copy type the call site inserts a copy, which keeps the
                // exact results of the Rust consumption either way.
                _ => "move ",
            };
            // A witness can consume even a Copy operand. Blood rejects
            // move and mut arguments in a backtracking match guard.
            if !mode.is_empty() {
                self.guard_effects += 1;
            }
            let call_mode = mode;
            params.push(format!("{mode}arg{index}: {mapped}"));
            let site_ty = self.check.expr_ty(arg);
            // A place rooted in a by-value parameter is owned by this
            // function: moving it (or one of its fields) into the operation
            // is exactly the Rust semantics, so no copy is required. Only a
            // root behind a shared borrow hits the Blood 0.0.19 wall.
            let mut place_root = arg;
            let mut indexed = false;
            loop {
                match place_root.kind {
                    E::Field(inner, _) => place_root = inner,
                    E::Index(inner, ..) => {
                        indexed = true;
                        place_root = inner;
                    }
                    _ => break,
                }
            }
            let owned_root = !indexed
                && if let E::Path(hir::QPath::Resolved(_, path)) = place_root.kind
                    && let Res::Local(hir_id) = path.res
                {
                    let body = self.tcx.hir_body_owned_by(self.id.expect_local());
                    (body.params.iter().any(|param| param.pat.hir_id == hir_id)
                        || (self.owned_move_items.contains(&hir_id) && self.owned_iterator_field(arg)))
                        && !self.check.expr_ty(place_root).is_ref()
                } else {
                    false
                };
            if call_mode == "move "
                && matches!(site_ty.peel_refs().kind(), ty::Param(_) | ty::Alias(..))
                && matches!(arg.kind, E::Index(..) | E::Field(..))
                && !owned_root
                && !self.program.types.is_copy(site_ty)
            {
                return Err("trait operation move of borrowed generic".into());
            }
            // A temporary or an owned parameter place already is an owned
            // value: passing it with move is exact and no copy is needed.
            // Copies are only inserted for operands behind a read or an
            // index, where Blood cannot move the value out.
            let temporary_operand = !matches!(arg.kind, E::Path(_) | E::Field(..) | E::Index(..));
            // An owned Copy local passed after its slice scope needs no
            // Clone dispatch. Rust Copy must never run a custom Clone here.
            let slice_owner = matches!(arg.kind, E::Path(_))
                && self
                    .place_root(arg)
                    .is_some_and(|id| self.slice_owners.contains(&id));
            let dereferenced = matches!(arg.kind, E::Unary(UnOp::Deref, inner)
                if self.check.expr_ty(inner).is_ref());
            let copy_place = !copied_elements.contains(&index)
                && (dereferenced || (!temporary_operand && !owned_root && !slice_owner));
            // Calling a by-value method on a borrowed loop element can
            // implicitly dereference the binding. Rust copies the referent,
            // so the witness must belong to T even when the path has type &T.
            let copy_ty = if index == 0 && method_has_receiver && site_override.is_none()
                && matches!(e.kind, E::MethodCall(..))
                && self.expr_local(arg).is_some()
                && let ty::Ref(_, inner, _) = *site_ty.kind()
                && matches!(inner.kind(), ty::Param(_))
                && site.first().and_then(|arg| arg.as_type()) == Some(inner)
                && self.check.expr_ty_adjusted(arg) == inner
            {
                inner
            } else {
                site_ty
            };
            if call_mode == "move "
                && copy_place
                && (matches!(copy_ty.kind(), ty::Param(_))
                    || direct_bound.is_some() && implementor == Some(copy_ty)
                    || projection_type == Some(copy_ty) && self.named_projection(copy_ty))
                && self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    copy_ty,
                )
            {
                // Blood treats a generic read as a loan even after .clone().
                // A concrete Copy witness returns an owned value without
                // dispatching Rust's potentially observable Clone operation.
                let witness = self.copy_witness(copy_ty)?;
                values.push(format!("move {witness}.copy_value({value})"));
            } else if call_mode == "move "
                && copy_place
                && self.program.types.is_copy(site_ty)
            {
                if matches!(site_ty.peel_refs().kind(), ty::Param(_) | ty::Alias(..))
                    && let Some(clone_trait) = self.clone_witness()
                {
                    values.push(format!("move {clone_trait}.clone_op({value})"));
                } else {
                    values.push(format!("move ({value}).clone()"));
                }
            } else {
                values.push(format!("{call_mode}{value}"));
            }
        }
        let mut output = |ty: Ty<'tcx>, symbolic_associations: bool| {
            // Keep the target in Deref's own witness. A caller's [T] is a
            // substitution, and its element parameter is out of scope here.
            if tcx.lang_items().deref_trait() == Some(owner)
                && let Some(projection) = owner_projection(ty)
            {
                return Ok(projection);
            }
            let ty = operand_type(ty);
            let self_output = implementor_is_contextual_self
                && implementor.is_some_and(|implementor| ty.peel_refs() == implementor);
            if let Some(projection) = owner_projection(ty) {
                Ok(projection)
            } else if projection_outer_type.is_some_and(|outer| ty.peel_refs() == outer) {
                Ok("Self".into())
            } else if projection_type.is_some_and(|projection| ty.peel_refs() == projection) {
                Ok(projection_parameter.clone().unwrap())
            } else if projection_parameter.is_some() && ty.peel_refs() == this {
                Ok(projection_parameter.clone().unwrap())
            } else if ty.peel_refs() == this || self_output {
                Ok("Self".into())
            } else if matches!(ty.peel_refs().kind(), ty::Param(param) if param.name == rustc_span::kw::SelfUpper)
            {
                Ok("Self".into())
            } else if nested_self(ty, this) {
                if owner != tr {
                    self.program
                        .types
                        .in_trait(tr, |types| types.signature_type(ty))
                        .map(|mapped| replace_type_token(&mapped, "BaSelf", "Self"))
                } else if self.nested_implementor(ty, implementor) {
                    self.nested_implementor_operation_type(owner, ty, implementor.unwrap())
                } else {
                    Err("nested Self trait operation".into())
                }
            } else if self.nested_implementor(ty, implementor) {
                self.nested_implementor_operation_type(owner, ty, implementor.unwrap())
            } else if ty.has_non_region_param()
                && representable_method_arg(ty)
                && !contains_projected_context(ty)
            {
                let rendered = fold_projection_params(ty);
                self.program
                    .types
                    .in_trait(tr, |types| types.signature_type(rendered))
            } else if ty.has_non_region_param() {
                self.projected_operation_type(
                    owner,
                    implementor,
                    ty,
                    symbolic_associations,
                    &mut nested,
                )
            } else {
                self.program
                    .types
                    .in_trait(tr, |types| types.signature_type(ty))
            }
        };
        let mut channel_error = false;
        let mut error_value = false;
        let mut error_conversion: Option<String> = None;
        let mut conversion_call: Option<crate::program::Key<'tcx>> = None;
        // Method-level type parameters are already instantiated from the
        // call site here, so a projection like <D as Deserializer>::Error with
        // a concrete implementor normalizes to the concrete error type; only
        // genuinely parametric projections survive normalization.
        let normalized_output = normalize(sig.output());
        let slice_loan = tcx.is_diagnostic_item(rustc_span::sym::BorrowMut, owner)
            && owner == tr
            && projection.is_none()
            && crate::types::mutable_slice(normalized_output)
            && !normalized_output.has_non_region_param()
            && matches!(sig.inputs(), [input] if matches!(input.kind(),
                ty::Ref(_, _, hir::Mutability::Mut)));
        let result = if let Some((value, error)) = result_parts(tcx, normalized_output) {
            let own = normalized_signature(tcx, self.key)?;
            // Projection aliases print distinct inherent/opaque markers even
            // for the same projection; compare def_id and args instead.
            let alias_projection = |alias: &ty::AliasTy<'tcx>| match alias.kind {
                ty::AliasTyKind::Projection { def_id } => Some((def_id, alias.args)),
                _ => None,
            };
            let projection_eq = |a: Ty<'tcx>, b: Ty<'tcx>| match (a.kind(), b.kind()) {
                (ty::Alias(_, x), ty::Alias(_, y)) => {
                    alias_projection(x).is_some_and(|x| alias_projection(y).is_some_and(|y| x == y))
                }
                _ => false,
            };
            let same = result_parts(tcx, own.output()).is_some_and(|(_, e)| {
                let e = tcx.erase_and_anonymize_regions(e);
                let error = tcx.erase_and_anonymize_regions(error);
                e == error || projection_eq(e, error)
            });
            let raw_value = result_parts(tcx, sig.output())
                .map(|(value, _)| value)
                .unwrap_or(value);
            let declaration_value = result_parts(tcx, declaration_sig.output())
                .map(|(value, _)| value)
                .unwrap_or(value);
            let output_value = if owner == tr
                && iterator_related_trait(tcx, owner)
                && has_owner_projection(tcx, owner, implementor, raw_value)
            {
                declaration_value
            } else {
                value
            };
            if self.program.types.error_needs_value(error) {
                // A captured Result remains a value at its match site.
                // Only propagation crosses the caller's error boundary.
                if !capture && !same {
                    return Err("trait operation error type".into());
                }
                let ty = format!(
                    "std.Result<{}, {}>",
                    output(output_value, true)?,
                    output(error, false)?
                );
                error_value = true;
                ty
            } else {
                // The operation yields the raw error value like every other
                // std.Result in the program: the wrapper only exists on the
                // channel, and the dispatch unwraps it exactly once. When the
                // operation error differs from the channel error but a unique
                // local From conversion exists, the dispatch converts on the
                // failure branch exactly like `?` does in Rust.
                // A captured operation keeps its own error type.
                if !capture && self.program.functions[&self.key].error.is_none() {
                    return Err("trait operation error type".into());
                }
                if !capture && !same {
                    let Some((_, own_error)) = result_parts(tcx, own.output()) else {
                        return Err("trait operation error type".into());
                    };
                    let Some((key, name)) = crate::lower::calls::scan_error_conversion(
                        tcx,
                        &self.program,
                        error,
                        own_error,
                    ) else {
                        return Err("trait operation error type".into());
                    };
                    conversion_call = Some(key);
                    error_conversion = Some(name);
                }
                channel_error = true;
                format!(
                    "std.Result<{}, {}>",
                    output(output_value, true)?,
                    output(error, false)?
                )
            }
        } else {
            if !slice_loan && self.program.types.borrowed(normalized_output)
                && !(site_override.is_some()
                    && tcx.lang_items().deref_trait() == Some(owner)
                    && self
                        .projected_deref_read(e)
                        .is_some_and(|(_, target)| target == normalized_output.peel_refs()))
                && !self.program.types.snapshot_ref(normalized_output)
                && !self.program.types.snapshot_borrowed_output(normalized_output)
            {
                return Err("borrowed trait operation result".into());
            }
            let declaration_projected = owner == tr
                && !matches!(declaration_sig.output().peel_refs().kind(), ty::Alias(..))
                && has_owner_projection(tcx, owner, implementor, declaration_sig.output())
                && !owner_projection_inside_projection(
                    tcx,
                    owner,
                    implementor,
                    declaration_sig.output(),
                );
            let projected = owner == tr
                && has_owner_projection(tcx, owner, implementor, sig.output());
            if tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, owner)
                && tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                && projection_type.is_some_and(|ty| projected_into_iter(tcx, ty))
            {
                // IntoIterator requires IntoIter: Iterator<Item = Self::Item>.
                // A concrete equality from this caller is not the shared ABI.
                "Option<Self_Item>".into()
            } else if owner == tr && tcx.is_lang_item(method, crate::LangItem::IteratorNext) {
                // A caller can equate Item with an unrelated trait projection.
                // Keep next's Option<Self::Item> in the iterator declaration.
                let item = tcx.get_diagnostic_item(rustc_span::sym::IteratorItem)
                    .ok_or("iterator item")?;
                format!("Option<{}>", projection_name(tcx, "Self", item))
            } else if projected
                && owner.is_local()
                && !method_own_generics
                && self.program.types.encodes_trait_type_parameters(owner)
                && matches!(declaration_sig.output().kind(), ty::Tuple(_))
                && !self.nested_implementor(sig.output(), implementor)
            {
                // The entire tuple belongs to the trait declaration. Keep
                // both its formal inputs and Self's associated types in scope.
                self.program
                    .types
                    .in_trait(owner, |types| types.signature_type(declaration_sig.output()))?
            } else if projected && !owner.is_local()
                && matches!(declaration_sig.output().kind(),
                    ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
            {
                self.program.types.in_trait(owner, |types| {
                    types.signature_type(declaration_sig.output())
                })?
            } else if projected && iterator_related_trait(tcx, owner) {
                output(declaration_sig.output(), true)?
            } else if declaration_projected {
                // Call-site normalization can erase a nested associated type
                // (for example Luma<Self::Subpixel> becoming Luma<u8>). The
                // witness is shared by implementors with different associated
                // types, so its output must keep the declaration projection.
                self.program
                    .types
                    .in_trait(owner, |types| types.signature_type(declaration_sig.output()))?
            } else {
                output(sig.output(), true)?
            }
        };
        if let Some(key) = conversion_call {
            self.calls.push(crate::program::Call {
                target: key,
                handles_error: false,
                origins: vec![None],
            });
        }
        let output_self = self_type_token(&result);
        if output_self
            && tcx.is_lang_item(method, crate::LangItem::IteratorNext)
            && let Some(iterator) = projection_type
            && implementor == Some(iterator)
            && !iterator_yields_owner(tcx, iterator)
        {
            // An equality in this caller cannot change the shared trait.
            return Err("uninferable static trait operation".into());
        }
        let explicit_static_implementor = implementor.and_then(|implementor| {
            if let Some(name) = direct_projection_implementor {
                return Some(name);
            }
            if let Some((name, bound)) = direct_bound {
                self.propagated_refs.borrow_mut().push(bound);
                return Some(name);
            }
            if output_self
                && tcx.is_lang_item(method, crate::LangItem::IteratorNext)
                && projection_type == Some(implementor)
            {
                projection_implementor.clone()
            } else if let ty::Param(param) = implementor.kind() {
                self.program.functions[&self.key]
                    .traits
                    .contains(&(owner, param.index))
                    .then(|| type_param_name(param.name, param.index))
            } else if !implementor.has_non_region_param() {
                self.program.types.signature_type(implementor).ok()
            } else {
                None
            }
        });
        if projection.is_none()
            && !input_self
            && !output_self
            && explicit_static_implementor.is_none()
        {
            return Err("uninferable static trait operation".into());
        }
        // One type can implement an operator for several operands.
        let receiver = site.iter().find_map(|arg| arg.as_type());
        let mut suffix_input = Vec::new();
        for (index, arg) in site.iter().enumerate().take(parents).skip(1) {
            if arg.as_type() == receiver {
                continue;
            }
            suffix_input.push(if formal_trait_parameter(index) {
                identity[index]
            } else {
                arg
            });
        }
        if !forwarded && !copied_pair {
            suffix_input.extend(site.iter().skip(parents));
        }
        let suffix: String = suffix_input
            .into_iter()
            .filter(|arg| arg.as_region().is_none())
            .map(|arg| {
                if let Some(source) = &projected_from {
                    return format!("_{source}");
                }
                let text = arg.as_type().map_or_else(
                    || format!("{arg}"),
                    |ty| {
                        let raw = ty;
                        let ty = ty.peel_refs();
                        if let Some(name) = &projection_from {
                            name.clone()
                        } else if let Some(text) = self.closure_operation_type(
                            tr,
                            owner,
                            implementor,
                            projection_outer_type,
                            projection_type,
                            projection_parameter.as_deref(),
                            raw,
                            &mut nested,
                        ) {
                            text
                        } else if let Some(projection) = owner_projection(ty) {
                            projection
                        } else if projection_outer_type.is_some_and(|outer| ty == outer)
                            || !formal_input(ty) && implementor.is_some_and(|implementor| ty == implementor)
                        {
                            "Self".into()
                        } else if matches!(raw.kind(), ty::Ref(_, _, hir::Mutability::Not))
                            && !ty.has_non_region_param()
                        {
                            format!("{raw}")
                        } else if ty.has_non_region_param() {
                            self.program
                                .types
                                .signature_type(ty)
                                .unwrap_or_else(|_| format!("{ty}"))
                        } else {
                            format!("{ty}")
                        }
                    },
                );
                format!("_{text}").replace(|c: char| !c.is_ascii_alphanumeric(), "_")
            })
            .collect();
        let method_name = tcx.item_name(method);
        let original_clone = tcx.is_lang_item(tr, crate::LangItem::Clone);
        if method_name.as_str() == "clone" && !original_clone {
            return Err("reserved trait operation".into());
        }
        let method_name =
            if tcx.is_lang_item(owner, crate::LangItem::Clone) && method_name.as_str() == "clone" {
                "clone_op"
            } else {
                method_name.as_str()
            };
        let name = if shared_input {
            format!("{method_name}_ref{suffix}")
        } else if let Some(assoc) = projection {
            format!(
                "{}_{method_name}{suffix}",
                snake_case(tcx.item_name(assoc).as_str())
            )
        } else {
            format!("{method_name}{suffix}")
        };
        if let Some(imp) = tcx.impl_of_assoc(self.id)
            && tcx
                .impl_item_implementor_ids(imp)
                .items()
                .any(|(_, &implemented)| implemented == self.id)
            && tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization()
                .def_id
                == owner
            && implementor.is_some_and(|implementor| {
                !implementor.has_non_region_param()
                    && tcx.erase_and_anonymize_regions(implementor)
                        == tcx.erase_and_anonymize_regions(
                            tcx.type_of(imp).instantiate_identity().skip_normalization(),
                        )
            })
        {
            return Err("recursive concrete trait witness".into());
        }
        let method_types = method_type_arguments(tcx, method, site);
        // A projected receiver (e.g. a callback consuming T::A::B)
        // dispatches on T just like a method returning that nested type.
        // Only the proven path used to render the operation may contribute
        // a parameter to the witness.
        if let Some((path, index)) = nested {
            let mut root = projection_outer_type.or(implementor);
            if let Some(prefix) = path.prefix {
                let Some(ty::Alias(_, alias)) = root.map(|ty| ty.kind()) else {
                    return Err("unproven projected witness".into());
                };
                if !matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if def_id == prefix)
                {
                    return Err("unrelated projected witness".into());
                }
                root = Some(alias.args.type_at(0));
            }
            if !owner.is_local()
                || !method_has_receiver
                || crate::types::associated_types(tcx, owner).len() != 1
                || !matches!(root.map(|t| t.kind()), Some(ty::Param(p)) if p.index == index)
            {
                return Err("unsupported nested trait operation".into());
            }
        }
        let owner_name = if parametric_asref {
            crate::types::ASREF_SLICE_WITNESS.to_string()
        } else {
            nested.map_or_else(|| trait_name(tcx, owner), |(path, _)| path.witness(tcx))
        };
        // A shared slice returned by a trait method borrows its sole shared
        // input. Blood must see that provenance in the witness row; otherwise
        // correct implementations look like escaping views. `Deref` is the
        // one standard exception whose target is associated: even when the
        // target type is opaque here, the trait contract is a borrow of the
        // receiver.
        let declared = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        let shared_slice_output = matches!(declared.output().kind(),
            ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice());
        let deref_view = tcx.lang_items().deref_trait() == Some(owner)
            && method_name == "deref";
        // AsRef's elided output lifetime is the receiver lifetime. The
        // witness row must carry that borrow because the trait parameter can
        // instantiate to a view; otherwise correct implementations look like
        // escaping views. This is a conservative provenance refinement even
        // for implementations backed by longer-lived storage.
        let as_ref_view = parametric_asref && method_name == "as_ref";
        // A fallible operation can lend the receiver's storage on success. The
        // shared region proves that the slice comes from its only input.
        let result_view = matches!(declared.inputs(), [input]
            if matches!(*input.kind(), ty::Ref(region, _, _)
                if result_parts(tcx, declared.output()).is_some_and(|(value, _)|
                    matches!(*value.kind(), ty::Ref(out, inner, hir::Mutability::Not)
                        if inner.is_slice() && out == region))));
        let view_row = if slice_loan || result_view {
            " from { arg0 }"
        } else if shared_slice_output || deref_view || as_ref_view || snapshot_conversion {
            let [input] = declared.inputs() else {
                return Err("ambiguous trait view provenance".into());
            };
            let ty::Ref(region, _source, hir::Mutability::Not) = *input.kind() else {
                return Err("expected shared trait view input".into());
            };
            // The operation is virtual: its witness contract is exactly the
            // Rust trait method, not an assumption that the implementor
            // reinterprets memory. When the output lifetime is the sole
            // input lifetime, carrying that provenance in the row is enough;
            // implementations that cannot be represented in Blood simply do
            // not receive an automatic row. Other output lifetimes stay
            // conservative.
            if !as_ref_view
                && !snapshot_conversion
                && !matches!(*declared.output().kind(), ty::Ref(out, _, hir::Mutability::Not)
                    if region == out)
            {
                return Err("unproven trait slice conversion".into());
            }
            " from { arg0 }"
        } else {
            ""
        };
        // Blood 0.0.23 does not propagate provenance when a view stored in a
        // local is fed through another trait operation. If the surrounding
        // function itself returns a shared view, that local would become the
        // visible lifetime boundary and the generated body cannot typecheck;
        // keep the Rust body untranslated instead of emitting a false view.
        if shared_slice_output && self.program.functions[&self.key].shared_view_input.is_some() {
            let body = self.tcx.hir_body_owned_by(self.id.expect_local());
            for (index, arg) in args.iter().enumerate() {
                if !matches!(sig.inputs()[index].kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice())
                {
                    continue;
                }
                let E::Path(hir::QPath::Resolved(_, path)) = arg.kind else {
                    continue;
                };
                let Res::Local(hir_id) = path.res else {
                    continue;
                };
                let is_parameter = body.params.iter().any(|param| param.pat.hir_id == hir_id);
                if !is_parameter {
                    return Err("shared trait operation view provenance".into());
                }
            }
        }
        // A foreign aggregate whose Rust type still carries a lifetime can
        // encode a real borrow in its opaque representation. Feeding it a
        // temporary owned slice snapshot would silently turn that borrow into
        // a dangling Blood view. Detect the snapshot call structurally here;
        // callee metadata is not yet reliable while translation is ordered.
        let snapshot_input = args.iter().any(|arg| {
            if !crate::types::shared_slice(self.check.expr_ty(arg)) {
                return false;
            }
            let arg = crate::program::strip_trivial_hir(arg);
            let (id, args) = match arg.kind {
                E::Call(fun, _) => {
                    let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
                        return false;
                    };
                    (id, args.skip_binder())
                }
                E::MethodCall(..) => {
                    let Some(id) = self.check.type_dependent_def_id(arg.hir_id) else {
                        return false;
                    };
                    (id, self.check.node_args(arg.hir_id))
                }
                _ => return false,
            };
            crate::lower::virtual_slice_conversion(
                tcx,
                &self.program.types,
                Key {
                    id,
                    args: Some(args),
                    array_views: 0,
                },
            )
            .is_some()
        });
        if snapshot_input
            && matches!(sig.output().kind(), ty::Adt(def, output_args)
                if !def.did().is_local() && output_args.regions().next().is_some())
        {
            return Err("borrowed aggregate from temporary slice snapshot".into());
        }
        let mut operation = Operation {
            owner,
            method,
            declaration: format!("fn {name}({}) -> {result}{view_row}", params.join(", ")),
            result: result.clone(),
            name: name.clone(),
            arg_count: sig.inputs().len() + usize::from(raw_writer),
            fallible: channel_error || error_value,
            error_value,
            constant: false,
            projection: projection.map(|assoc| (assoc, site)),
            method_types,
            witness: parametric_asref.then(|| Witness::Named(crate::types::ASREF_SLICE_WITNESS.to_string())),
            nested_witness: nested.map(|(path, index)| crate::program::NestedWitness {
                path,
                index,
                slice: None,
            }),
            byte_buffer_args,
        };
        let io_write_fmt = crate::program::std_io_trait(tcx, owner)
            && tcx.def_path_str(owner).as_str() == "std::io::Write"
            && method_name == "write_fmt";
        if io_write_fmt {
            if args.get(1).is_none_or(|template| {
                !self.expr_substitutions.contains_key(&template.hir_id)
            }) {
                return Err("io fmt arguments provenance".into());
            }
            operation.declaration = operation
                .declaration
                .replace("BaFmtArguments", "BaIoFmtArguments");
        }
        // Keep the generic call virtual even when all local impls inherit
        // the method. Only a concrete witness may select the default body.
        for key in self.program.default_targets(&operation) {
            let Some(args) = key.args else { continue };
            // A witness supplies Self but no extra type arguments or bounds.
            if method_generics.count() != 1
                || !tcx.explicit_clauses_of(method).clauses.is_empty()
                || !self.program.functions.contains_key(&Key::original(method))
                || self.specialization_key(method, args)? != key
                || !ty::Instance::try_resolve(
                    tcx,
                    ty::TypingEnv::fully_monomorphized(),
                    method,
                    args,
                )
                .ok()
                .flatten()
                .is_some_and(|instance| instance.def_id() == method && instance.args == args)
            {
                return Err("inherited trait operation witness".into());
            }
            if !self.program.functions.contains_key(&key) {
                self.request = Some(key);
                return Err("inherited trait operation witness".into());
            }
        }
        let reduction_step = if tcx.crate_name(operation.owner.krate).as_str() == "core"
            && tcx.is_lang_item(operation.owner, crate::LangItem::Iterator)
            && matches!(tcx.item_name(operation.method).as_str(), "all" | "any")
        {
            Some("next")
        } else {
            None
        };
        if let Some(step_name) = reduction_step
            && let Some(step) = tcx
                .associated_items(operation.owner)
                .in_definition_order()
                .find(|item| item.name().as_str() == step_name)
        {
            self.operations.push(Operation {
                owner: operation.owner,
                method: step.def_id,
                name: step_name.into(),
                declaration: format!(
                    "fn {step_name}(mut arg0: Self) -> Option<Self_Item>"
                ),
                result: "Option<Self_Item>".into(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
        }
        // std::io::Write::write_fmt's default body lowers to write_all for
        // every format fragment, and write_all's default body lowers to write
        // for each partial fragment. A virtual Write witness using either
        // inherited method must therefore carry its primitive dependencies even
        // when the caller never invokes them directly. The declaration is read
        // from the resolved trait item, not from the call site's crate or
        // function names.
        if io_write_fmt || (crate::program::std_io_trait(tcx, owner)
            && tcx.def_path_str(owner).as_str() == "std::io::Write"
            && method_name == "write_all") {
            for (method_name, declaration, result) in [
                (
                    "write",
                    "fn write(mut arg0: Self, arg1: [u8]) -> std.Result<u64, BaIoError>",
                    "std.Result<u64, BaIoError>",
                ),
                (
                    "write_all",
                    "fn write_all(mut arg0: Self, arg1: [u8]) -> std.Result<(), BaIoError>",
                    "std.Result<(), BaIoError>",
                ),
            ] {
                if let Some(dependency) = tcx
                    .associated_items(operation.owner)
                    .in_definition_order()
                    .find(|item| item.name().as_str() == method_name)
                    && !self.operations.iter().any(|operation| operation.method == dependency.def_id)
                {
                    self.operations.push(Operation {
                        owner: operation.owner,
                        method: dependency.def_id,
                        name: method_name.into(),
                        declaration: declaration.into(),
                        result: result.into(),
                        arg_count: 2,
                        fallible: true,
                        error_value: false,
                        constant: false,
                        projection: None,
                        method_types: Vec::new(),
                        nested_witness: None,
                        witness: None,
                        byte_buffer_args: Vec::new(),
                    });
                }
            }
        }
        if tr.is_local()
            && self.program.types.encodes_trait_type_parameters(tr)
            && site.iter().skip(1).any(|arg| arg.as_const().is_some())
        {
            self.propagated_refs
                .borrow_mut()
                .push(ty::TraitRef::from_assoc(tcx, tr, site));
        }
        if let Some(implementor) = implementor
            && !implementor.has_non_region_param()
            && crate::program::covering_impl(tcx, owner, implementor).is_some()
        {
            if !self.concrete_open_impl_supported(owner, implementor) {
                return Err("open trait implementor witness".into());
            }
            self.open_trait_impls
                .borrow_mut()
                .push((owner, implementor));
        }
        self.operations.push(operation);
        // A projected receiver already supplies the outer implementor.
        // Iterator<Item = Self> can return Option<Self> through this row.
        let static_implementor =
            if !(method_has_receiver && projection.is_some())
                && !input_self
                && (output_self || explicit_static_implementor.is_some())
            {
                if explicit_static_implementor.is_some() {
                    explicit_static_implementor
                } else {
                    let output_ty = self.check.expr_ty(e).peel_refs();
                    match output_ty.kind() {
                        ty::Param(param)
                            if self.program.functions[&self.key]
                                .traits
                                .contains(&(owner, param.index)) =>
                        {
                            Some(type_param_name(param.name, param.index))
                        }
                        ty::Param(_) => return Err("uninferable static trait operation".into()),
                        _ if !output_ty.has_non_region_param() => {
                            Some(self.program.types.signature_type(output_ty)?)
                        }
                        _ => return Err("uninferable static trait operation".into()),
                    }
                }
            } else {
                None
            };
        let compound_rhs = if compound_assign && args.len() == 2 {
            let rhs = self.unique_local(format!("baCompound{}", e.hir_id.local_id.as_u32()));
            // Hoist the operand exactly as it was prepared for the call:
            // the copy insertion that makes a read-sourced generic movable
            // has to survive in the binding, or the move of the hoisted
            // local mutates the borrow it was copied from.
            let (bound, moved) = if let Some(rest) = values[1].strip_prefix("move ") {
                (rest.to_string(), format!("move {rhs}"))
            } else {
                (values[1].clone(), rhs.clone())
            };
            values[1] = moved;
            Some((rhs, bound))
        } else {
            None
        };
        // A borrowed row in a chunk loop cannot lend its local elements
        // past the iteration. Copy the receiver for an immediate slice read.
        // For an associated value returned by value, isolate the call in
        // a helper so the result has an explicit empty provenance row.
        let mut copied_projection = None;
        if method_has_receiver && owner == tr && owner.is_local()
            && nested.is_none() && site.len() == 1 && method_generics.count() == 1
            && crate::types::copy_bound(tcx, owner)
            && let [input] = declared.inputs()
            && matches!(input.kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == tcx.types.self_param)
            && let [value] = values.as_mut_slice()
            && let Some(implementor) = implementor
            && matches!(implementor.kind(), ty::Param(_))
        {
            if shared_slice_output
                && let hir::Node::Expr(access) = tcx.parent_hir_node(e.hir_id)
                && let E::MethodCall(_, receiver, [], _) = access.kind
                && receiver.hir_id == e.hir_id
                && let Some(access_id) = self.check.type_dependent_def_id(access.hir_id)
                && self.inherent_slice_method(access_id, &["last", "first"])
                && let hir::Node::Expr(unwrap) = tcx.parent_hir_node(access.hir_id)
                && let E::MethodCall(segment, _, [], _) = unwrap.kind
                && segment.ident.name.as_str() == "unwrap"
                && let hir::Node::Arm(arm) = tcx.parent_hir_node(unwrap.hir_id)
                && arm.body.hir_id == unwrap.hir_id
                && let hir::Node::Expr(choice) = tcx.parent_hir_node(arm.hir_id)
                && matches!(choice.kind, E::Match(_, _, hir::MatchSource::Normal))
                && let hir::Node::Expr(deref) = tcx.parent_hir_node(choice.hir_id)
                && matches!(deref.kind, E::Unary(hir::UnOp::Deref, _))
                && tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(tcx, self.id), self.check.expr_ty(deref))
            {
                let copy = self.copy_witness(implementor)?;
                *value = format!("{copy}.copy_value({value})");
            } else if !self.chunk_loop_calls.is_empty()
                && let ty::Alias(_, associated) = declared.output().kind()
                && let ty::AliasTyKind::Projection { def_id } = associated.kind
                && tcx.parent(def_id) == owner
                && crate::types::associated_types(tcx, owner).len() == 1
                && self.program.types.is_copy(normalized_output)
            {
                let helper = format!("baRead_{owner_name}_{name}");
                let declaration = format!(
                    "priv fn {helper}<S: Copy, P: Copy + {owner_name}<S>>(p: P) -> S from {{}} {{ {owner_name}.{name}(p) }}"
                );
                self.program.types.witness_declarations.borrow_mut().insert(helper.clone(), declaration);
                let receiver = self.ty(implementor)?;
                let output = self.ty(normalized_output)?;
                copied_projection = Some(format!("{helper}<{output}, {receiver}>({value})"));
            }
        }
        let mut call =
            if let Some(copy) = copied_projection {
                copy
            } else if slice_loan {
                format!("baLoan_{owner_name}_{name}({})", values.join(", "))
            } else if let Some(implementor) = projection_implementor.or(static_implementor.clone()) {
                format!("{owner_name}.{name}<{implementor}>({})", values.join(", "))
            } else {
                format!("{owner_name}.{name}({})", values.join(", "))
            };
        if !range_bounds.is_empty() {
            range_bounds.push(call);
            call = super::block(&range_bounds);
        }
        if let Some(binding) = receiver_binding {
            call = format!("{{ {binding}; {call} }}");
        }
        if let Some((rhs, value)) = compound_rhs {
            call = format!("{{ let {rhs} = {value}; {call} }}");
        }
        if let Some(implementor) = static_implementor {
            let local = self.unique_local(format!("baTrait{}", e.hir_id.local_id.as_u32()));
            let mut annotated = result.clone();
            for item in tcx.associated_items(owner).in_definition_order() {
                if item.is_type() && !item.is_impl_trait_in_trait() {
                    annotated = replace_type_token(
                        &annotated,
                        &projection_name(tcx, "Self", item.def_id),
                        &projection_name(tcx, &implementor, item.def_id),
                    );
                }
            }
            let annotated = replace_self_type(&annotated, &implementor);
            call = format!("{{ let {local}: {annotated} = {call}; {local} }}");
        }
        if capture {
            // A witnessed operation already yields the normalized std.Result
            // value with the raw error payload; capturing is a passthrough.
            return Ok(call);
        }
        if channel_error {
            let channel = self.program.functions[&self.key]
                .error
                .clone()
                .ok_or("trait operation error type")?;
            let payload = match &error_conversion {
                Some(conversion) => format!("{conversion}(baErr)"),
                None if result_view => "(baErr).clone()".into(),
                None => "baErr".into(),
            };
            return Ok(format!(
                "(match {call} {{ .Ok(baOk) => baOk, .Err(baErr) => {{ fail {channel} {{ value: {payload} }} }} }})"
            ));
        }
        Ok(call)
    }
}
