use super::*;
use crate::types::{
    projection_name, projection_owner_name, result_parts, trait_includes, trait_name,
};
use rustc_middle::ty::TypeVisitableExt;

// A Blood trait cannot declare associated types or generic operations. Pass the
// associated types as trait parameters and declare only the operations used,
// with the method arguments fixed by the call site.
#[derive(Clone)]
pub struct Operation {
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
    pub projection: Option<DefId>,
    pub concrete_witness: bool,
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

fn replace_type_token(ty: &str, token: &str, replacement: &str) -> String {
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
    ty: Ty<'tcx>,
    nested: bool,
) -> bool {
    let ty = ty.peel_refs();
    if !ty.has_non_region_param()
        || (!nested && implementor.is_some_and(|implementor| ty == implementor))
        || projection_outer_type.is_some_and(|outer| ty == outer)
        || projection_type.is_some_and(|projection| ty == projection)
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
            inner,
            true,
        )
    };
    match ty.kind() {
        ty::Array(inner, _) => again(*inner),
        ty::Slice(inner) => again(*inner),
        ty::Tuple(fields) => fields.iter().all(again),
        ty::Adt(_, args) => args.types().all(again),
        _ => false,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn projection_operands(
        &self,
        owner: DefId,
        ty: Ty<'tcx>,
        replacements: &mut Vec<(String, String)>,
    ) -> bool {
        let tcx = self.tcx;
        let function = &self.program.functions[&self.key];
        if !ty.has_non_region_param() {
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
            ty::Array(inner, _) => self.projection_operands(owner, *inner, replacements),
            ty::Ref(_, inner, hir::Mutability::Not) if self.program.types.is_copy(*inner) => {
                self.projection_operands(owner, *inner, replacements)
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
                    if tcx.parent(bound.def_id()) != owner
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
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.projection_operands(owner, field, replacements)),
            ty::Adt(_, args) => args
                .types()
                .all(|field| self.projection_operands(owner, field, replacements)),
            _ => false,
        }
    }

    // Operation signatures live inside the witness trait, where an associated
    // type is named after Self. A caller writes the same projection after its
    // own type parameter. Translate the type in the caller scope first, then
    // rebind every projection token to the witness declaration scope. Type
    // parameters not represented by such a projection remain method-generic
    // and therefore cannot appear in a Blood trait operation.
    fn projected_operation_type(&self, owner: DefId, ty: Ty<'tcx>) -> Code {
        let mut replacements = Vec::new();
        if !self.projection_operands(owner, ty, &mut replacements) || replacements.is_empty() {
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

    // Blood traits have no associated constants. Represent a constant used
    // through a bounded type parameter as a zero-argument trait operation,
    // passing the implementing type explicitly at the call site.
    pub(super) fn constant_operation(&mut self, id: DefId, e: &'tcx Expr<'tcx>) -> Code {
        let tcx = self.tcx;
        let const_trait = tcx
            .trait_of_assoc(id)
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let args = self.check.node_args(e.hir_id);
        let self_ty = args
            .iter()
            .find_map(|arg| arg.as_type())
            .ok_or_else(|| format!("generic constant {}", tcx.def_path_str(id)))?;
        let function = &self.program.functions[&self.key];
        let type_param = |param: ty::ParamTy| type_param_name(param.name, param.index);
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
            _ => return Err(format!("generic constant {}", tcx.def_path_str(id))),
        };
        let raw_ty = tcx.type_of(id).instantiate(tcx, args).skip_normalization();
        let output = match raw_ty.kind() {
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
            projection,
            concrete_witness: false,
        });
        let owner = trait_name(tcx, owner);
        Ok(format!("{owner}.{name}<{implementor}>()"))
    }

    // These std iterator constructors are structural. They do not depend on
    // the inner iterator implementation, unlike the other trait operations.
    fn iterator_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        let output = self.check.expr_ty(e).peel_refs();
        let adaptor = crate::types::std_iter_adaptor(self.tcx, output)?;
        if matches!(adaptor, "cycle" | "fuse" | "enumerate") != args.is_empty()
            || matches!(adaptor, "skip" | "take") != (args.len() == 1)
        {
            return None;
        }
        let rendered = self.ty(output).ok()?;
        let input = self.check.expr_ty(receiver).peel_refs();
        let value = self.direct_value(receiver).ok()?;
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
            let (Some(clone_owner), Some(clone_method)) = (
                self.tcx.lang_items().clone_trait(),
                self.tcx.lang_items().clone_fn(),
            ) else {
                return None;
            };
            let held = self.unique_local(format!("baCycleInput{}", e.hir_id.local_id.as_u32()));
            let original =
                self.unique_local(format!("baCycleOriginal{}", e.hir_id.local_id.as_u32()));
            let input_rendered = self.ty(input).ok()?;
            self.operations.push(Operation {
                owner: clone_owner,
                method: clone_method,
                name: "clone_op".into(),
                declaration: "fn clone_op(arg0: Self) -> Self".into(),
                result: "Self".into(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                concrete_witness: false,
            });
            let clone_trait = trait_name(self.tcx, clone_owner);
            return Some(Ok(format!(
                "{{ let {held}: {input_rendered} = {value}; let {original} = {clone_trait}.clone_op({held}); {rendered} {{ orig: {original}, iter: move {held} }} }}"
            )));
        }
        let body = match adaptor {
            "fuse" => format!("iter: .Some({value})"),
            "enumerate" => format!("iter: {value}, count: 0"),
            "skip" | "take" => {
                let limit = self.direct_value(&args[0]).ok()?;
                format!("iter: {value}, n: {limit}")
            }
            _ => return None,
        };
        Some(Ok(format!("{rendered} {{ {body} }}")))
    }

    // std::iter::Fuse is represented structurally as `{ iter: Option<I> }`.
    // Forward observer/mutation operations with the exact take/reinsert
    // protocol: once the inner iterator returns None the option stays None,
    // while a Some result carries the advanced inner iterator back into the
    // fuse. This is a property of the std type, not of an arbitrary adaptor.
    fn fuse_iterator_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        tr: DefId,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let tcx = self.tcx;
        if !tcx.is_lang_item(tr, crate::LangItem::Iterator) {
            return None;
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if !crate::types::is_std_iter_fuse(tcx, receiver_ty) {
            return None;
        }
        let ty::Adt(_, args) = receiver_ty.kind() else {
            return None;
        };
        let inner_ty = args.type_at(0).peel_refs();
        if !matches!(receiver.kind, E::Path(_) | E::Field(..)) {
            return None;
        }
        let owner_name = trait_name(tcx, tr);
        let method_name = tcx.item_name(method);
        let place = self.direct_value(receiver).ok()?;
        let result_ty = self.ty(self.check.expr_ty(e)).ok()?;
        let serial = e.hir_id.local_id.as_u32();
        let inner = self.unique_local(format!("baFuseInner{serial}"));
        let mut concrete = None;
        if let ty::Param(param) = inner_ty.kind() {
            if !self.program.functions[&self.key]
                .traits
                .contains(&(tr, param.index))
            {
                return None;
            }
        } else {
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let instance =
                ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[inner_ty.into()]))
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
                        concrete_witness: false,
                    });
                    format!("{owner_name}.{}(move {{value}})", method_name.as_str())
                };
                let call = call.replace("{value}", &inner);
                Some(Ok(format!(
                    "match move {place}.iter {{ .None => {none}, .Some({inner}) => {call} }}"
                )))
            }
            "next" => {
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
                        name: "next".into(),
                        declaration: "fn next(mut arg0: Self) -> Option<Self_Item>".into(),
                        result: "Option<Self_Item>".into(),
                        arg_count: 1,
                        fallible: false,
                        error_value: false,
                        constant: false,
                        projection: None,
                        concrete_witness: false,
                    });
                    format!("{owner_name}.next(mut {{value}})")
                };
                let cur = self.unique_local(format!("baFuseCurrent{serial}"));
                let out = self.unique_local(format!("baFuseOut{serial}"));
                let call = call.replace("{value}", &cur);
                Some(Ok(format!(
                    "match move {place}.iter {{\n    .None => {{\n        {place}.iter = .None\n        {result_ty}.None\n    }},\n    .Some({inner}) => {{\n        let {cur} = {inner}\n        let {out} = {call}\n        {place}.iter = if {out}.is_some() {{ .Some({cur}) }} else {{ .None }}\n        {out}\n    }}\n}}"
                )))
            }
            "size_hint" => {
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
                        name: "size_hint".into(),
                        declaration: "fn size_hint(arg0: Self) -> (u64, Option<u64>)".into(),
                        result: "(u64, Option<u64>)".into(),
                        arg_count: 1,
                        fallible: false,
                        error_value: false,
                        constant: false,
                        projection: None,
                        concrete_witness: false,
                    });
                    format!("{owner_name}.size_hint({{value}})")
                };
                let call = call.replace("{value}", &inner);
                Some(Ok(format!(
                    "match {place}.iter {{ .None => (0u64, .Some(0u64)), .Some({inner}) => {call} }}"
                )))
            }
            _ => None,
        }
    }

    pub(super) fn trait_operation(&mut self, e: &'tcx Expr<'tcx>, capture: bool) -> Option<Code> {
        let E::MethodCall(_, receiver, args, _) = e.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        let receiver_ty = self.check.expr_ty(receiver);
        if let Some(tr) = self.tcx.trait_of_assoc(method) {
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
                && matches!(
                    self.tcx.item_name(method).as_str(),
                    "cycle" | "fuse" | "enumerate" | "skip" | "take"
                )
                && let Some(code) = self.iterator_constructor(e, receiver, args)
            {
                return Some(code);
            }
            if let Some(code) = self.fuse_iterator_operation(e, tr, method, receiver) {
                return Some(code);
            }
        }
        let tr = self.bound_trait(method, receiver_ty).or_else(|| {
            let tr = self.tcx.trait_of_assoc(method)?;
            let parents = self.tcx.generics_of(tr).count();
            let projected_trait_argument = self
                .check
                .node_args(e.hir_id)
                .iter()
                .take(parents)
                .filter_map(|arg| arg.as_type())
                .any(|ty| {
                    ty.walk()
                        .filter_map(|arg| arg.as_type())
                        .any(|part| self.projected_receiver(part))
                });
            (self.projected_receiver(receiver_ty) || projected_trait_argument).then_some(tr)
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
        let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
        Some(self.call_operation(e, tr, method, &all, capture))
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
        let tcx = self.tcx;
        let site = site_override.unwrap_or_else(|| self.check.node_args(e.hir_id));
        let mut owner = tr;
        let mut projection = None;
        let mut projection_parameter = None;
        let mut projection_implementor = None;
        let mut projection_type = None;
        let mut projection_outer_type = None;
        let method_has_receiver = tcx
            .opt_associated_item(method)
            .is_some_and(|item| item.is_method());
        if method_has_receiver
            && let Some(receiver) = args.first()
            && let ty::Alias(_, alias) = self.check.expr_ty(receiver).peel_refs().kind()
            && let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
            && let ty::Param(param) = alias.args.type_at(0).kind()
        {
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
                    projection_type = Some(self.check.expr_ty(receiver).peel_refs());
                    projection_outer_type = Some(alias.args.type_at(0));
                    owner = outer;
                    projection = Some(assoc);
                    projection_parameter = Some(projection_name(tcx, "Self", assoc));
                    projection_implementor = Some(type_param_name(param.name, param.index));
                }
            }
        }
        let parents = tcx.generics_of(tr).count();
        let identity = ty::GenericArgs::identity_for_item(tcx, method);
        let expected = tcx.generics_of(method).count();
        let mixed = if site.len() == expected {
            site
        } else {
            tcx.mk_args_from_iter(
                identity
                    .iter()
                    .enumerate()
                    .map(|(index, arg)| site.get(index).copied().unwrap_or(arg)),
            )
        };
        let sig = tcx
            .fn_sig(method)
            .instantiate(tcx, mixed)
            .skip_normalization();
        let sig = tcx.instantiate_bound_regions_with_erased(sig);
        if projection.is_none() {
            let function = &self.program.functions[&self.key];
            let site_types = site.iter().filter_map(|arg| arg.as_type());
            'site_args: for arg in site_types {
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
        let implementor = site
            .iter()
            .find_map(|arg| arg.as_type())
            .map(|ty| ty.peel_refs());
        let representable_method_arg = |ty: Ty<'tcx>| {
            representable_method_ty(
                tcx,
                owner,
                implementor,
                projection_outer_type,
                projection_type,
                ty,
                false,
            )
        };
        if site
            .iter()
            .skip(parents)
            .filter_map(|arg| arg.as_type())
            .any(|ty| !representable_method_arg(ty))
        {
            return Err("generic trait operation".into());
        }
        if sig.safety().is_unsafe() || sig.inputs().len() != args.len() {
            return Err("unsupported trait operation".into());
        }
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
        if self.overwritten_argument(args) {
            return Err("argument changed by a later argument".into());
        }
        let compound_assign = tcx.item_name(method).as_str().ends_with("_assign");
        let mut lowered: Vec<Option<String>> = vec![None; args.len()];
        if compound_assign && args.len() == 2 {
            lowered[1] = Some(self.direct_value(args[1])?);
            lowered[0] = Some(self.direct_value(args[0])?);
        } else {
            for (index, arg) in args.iter().enumerate() {
                lowered[index] = Some(self.direct_value(arg)?);
            }
        }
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
        for (index, (&arg, &raw_ty)) in args.iter().zip(sig.inputs()).enumerate() {
            let ty = operand_type(raw_ty);
            // An explicit `&mut place` reborrow lowers to the place itself
            // (Blood passes mutable places directly), so it is as much of a
            // place as the plain path: peel the reborrow layers here.
            let mut peeled = arg;
            while let E::AddrOf(_, _, inner) | E::Use(inner, _) | E::DropTemps(inner) = peeled.kind
            {
                peeled = inner;
            }
            let place = matches!(peeled.kind, E::Path(_) | E::Field(..));
            let value = lowered[index].clone().unwrap();
            let self_input = implementor_is_contextual_self
                && implementor.is_some_and(|implementor| ty.peel_refs() == implementor);
            let mapped = if let Some(projection) = owner_projection(ty) {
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
            } else if ty.has_non_region_param() {
                self.projected_operation_type(owner, ty)
                    .map_err(|_| "generic trait operation argument".to_string())?
            } else {
                self.program.types.signature_type(ty)?
            };
            let projection_operand = owner_projection(ty).is_some()
                || projection_type.is_some_and(|projection| ty.peel_refs() == projection)
                || (projection_parameter.is_some() && ty.peel_refs() == this);
            // Associated-type operands need one owned ABI: the trait
            // declaration cannot depend on the concrete type a caller happened
            // to choose, even for an ordinary instance method.
            let owned_projection_abi = projection_operand;
            let abi_ty = if self_input || ty.peel_refs() == this {
                implementor.unwrap_or(ty)
            } else {
                ty
            };
            let mode = match ty.kind() {
                ty::Ref(_, _, hir::Mutability::Mut) if place => "mut ",
                ty::Ref(_, _, hir::Mutability::Mut) => {
                    return Err("trait operation receiver".into());
                }
                ty::Ref(..) => "",
                // Associated-type parameters of a Blood trait are affine in
                // the trait declaration even when one caller can prove the
                // projection Copy. Keep the witness ABI owned and independent
                // of which caller happened to emit the operation. A by-value
                // Self input is owned by the Rust method as the implementor,
                // not as the opaque trait-self placeholder.
                _ if owned_projection_abi || !self.program.types.is_copy(abi_ty) => "move ",
                _ => "",
            };
            params.push(format!("{mode}arg{index}: {mapped}"));
            values.push(format!("{mode}{value}"));
        }
        let output = |ty: Ty<'tcx>| {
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
            } else if ty.has_non_region_param() {
                self.projected_operation_type(owner, ty)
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
            if self.program.types.error_needs_value(error) {
                if !same {
                    return Err("trait operation error type".into());
                }
                let ty = format!("std.Result<{}, {}>", output(value)?, output(error)?);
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
                format!("std.Result<{}, {}>", output(value)?, output(error)?)
            }
        } else {
            if self.program.types.borrowed(sig.output())
                && !self.program.types.snapshot_ref(sig.output())
                && !self.program.types.snapshot_borrowed_output(sig.output())
            {
                return Err("borrowed trait operation result".into());
            }
            output(sig.output())?
        };
        if let Some(key) = conversion_call {
            self.calls.push(crate::program::Call {
                target: key,
                handles_error: false,
                origins: vec![None],
            });
        }
        let output_self = self_type_token(&result);
        let explicit_static_implementor = implementor.and_then(|implementor| {
            if let ty::Param(param) = implementor.kind() {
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
        let operands = site
            .iter()
            .take(parents)
            .skip(1)
            .filter(|arg| arg.as_type() != receiver);
        let suffix: String = operands
            .chain(site.iter().skip(parents))
            .filter(|arg| arg.as_region().is_none())
            .map(|arg| {
                let text = arg.as_type().map_or_else(
                    || format!("{arg}"),
                    |ty| {
                        let raw = ty;
                        let ty = ty.peel_refs();
                        if let Some(projection) = owner_projection(ty) {
                            projection
                        } else if projection_outer_type.is_some_and(|outer| ty == outer)
                            || implementor.is_some_and(|implementor| ty == implementor)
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
        let name = if let Some(assoc) = projection {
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
        let owner_name = trait_name(tcx, owner);
        self.operations.push(Operation {
            owner,
            method,
            declaration: format!("fn {name}({}) -> {result}", params.join(", ")),
            result: result.clone(),
            name: name.clone(),
            arg_count: args.len(),
            fallible: channel_error || error_value,
            error_value,
            constant: false,
            projection,
            concrete_witness: implementor
                .is_some_and(|implementor| !implementor.has_non_region_param()),
        });
        let static_implementor =
            if !input_self && (output_self || explicit_static_implementor.is_some()) {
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
            values[1] = if values[1].starts_with("move ") {
                format!("move {rhs}")
            } else {
                rhs.clone()
            };
            Some((rhs, lowered[1].clone().unwrap()))
        } else {
            None
        };
        let mut call =
            if let Some(implementor) = projection_implementor.or(static_implementor.clone()) {
                format!("{owner_name}.{name}<{implementor}>({})", values.join(", "))
            } else {
                format!("{owner_name}.{name}({})", values.join(", "))
            };
        if let Some((rhs, value)) = compound_rhs {
            call = format!("{{ let {rhs} = {value}; {call} }}");
        }
        if let Some(implementor) = static_implementor {
            let local = self.unique_local(format!("baTrait{}", e.hir_id.local_id.as_u32()));
            let annotated = replace_self_type(&result, &implementor);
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
                None => "baErr".into(),
            };
            return Ok(format!(
                "(match {call} {{ .Ok(baOk) => baOk, .Err(baErr) => {{ fail {channel} {{ value: {payload} }} }} }})"
            ));
        }
        Ok(call)
    }
}
