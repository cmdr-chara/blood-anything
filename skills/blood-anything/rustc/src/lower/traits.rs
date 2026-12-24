use super::*;
use crate::types::{ident, result_parts, trait_name};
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
    pub arg_count: usize,
    pub fallible: bool,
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

impl<'tcx> Lower<'_, 'tcx> {
    fn bound_trait(&self, method: DefId, receiver: Ty<'tcx>) -> Option<DefId> {
        let tr = self.tcx.trait_of_assoc(method)?;
        let ty::Param(param) = receiver.peel_refs().kind() else {
            return None;
        };
        self.program.functions[&self.key]
            .traits
            .contains(&(tr, param.index))
            .then_some(tr)
    }

    pub(super) fn trait_operation(&mut self, e: &'tcx Expr<'tcx>, capture: bool) -> Option<Code> {
        let E::MethodCall(_, receiver, args, _) = e.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(e.hir_id)?;
        let tr = self.bound_trait(method, self.check.expr_ty(receiver))?;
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
        let tcx = self.tcx;
        let site = self.check.node_args(e.hir_id);
        let parents = tcx.generics_of(tr).count();
        if site
            .iter()
            .skip(parents)
            .any(|arg| arg.has_non_region_param())
        {
            return Err("generic trait operation".into());
        }
        let identity = ty::GenericArgs::identity_for_item(tcx, tr);
        let mixed = tcx.mk_args_from_iter(identity.iter().chain(site.iter().skip(parents)));
        let sig = tcx
            .fn_sig(method)
            .instantiate(tcx, mixed)
            .skip_normalization();
        let sig = tcx.instantiate_bound_regions_with_erased(sig);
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
        for (index, (&arg, &ty)) in args.iter().zip(sig.inputs()).enumerate() {
            let place = matches!(arg.kind, E::Path(_) | E::Field(..));
            let value = self.direct_value(arg)?;
            let mapped = if ty.peel_refs() == this {
                input_self = true;
                "Self".into()
            } else if nested_self(ty, this) {
                return Err("nested Self trait operation".into());
            } else if ty.has_non_region_param() || dynamic(ty).is_some() {
                return Err("generic trait operation argument".into());
            } else {
                self.program.types.signature_type(ty)?
            };
            let mode = match ty.kind() {
                ty::Ref(_, _, hir::Mutability::Mut) if place => "mut ",
                ty::Ref(_, _, hir::Mutability::Mut) => {
                    return Err("trait operation receiver".into());
                }
                ty::Ref(..) => "",
                _ if !self.program.types.is_copy(ty) => "move ",
                _ => "",
            };
            params.push(format!("{mode}arg{index}: {mapped}"));
            let mode = if mode == "move " && !place { "" } else { mode };
            values.push(format!("{mode}{value}"));
        }
        let output = |ty: Ty<'tcx>| {
            if ty.peel_refs() == this {
                Ok("Self".into())
            } else if nested_self(ty, this) {
                Err("nested Self trait operation".into())
            } else {
                self.program
                    .types
                    .in_trait(tr, |types| types.signature_type(ty))
            }
        };
        let mut wrapper = None;
        let result = if let Some((value, error)) = result_parts(tcx, sig.output()) {
            let own = normalized_signature(tcx, self.key)?;
            let same = result_parts(tcx, own.output()).is_some_and(|(_, e)| {
                tcx.erase_and_anonymize_regions(e) == tcx.erase_and_anonymize_regions(error)
            });
            let name = self.program.functions[&self.key].error.clone();
            let name = name.filter(|_| same).ok_or("trait operation error type")?;
            let ty = format!("std.Result<{}, {name}>", output(value)?);
            wrapper = Some(name);
            ty
        } else {
            if self.program.types.borrowed(sig.output()) {
                return Err("borrowed trait operation result".into());
            }
            output(sig.output())?
        };
        let output_self = self_type_token(&result);
        if !input_self && !output_self {
            return Err("uninferable static trait operation".into());
        }
        let suffix: String = site
            .iter()
            .skip(parents)
            .filter(|arg| arg.as_region().is_none())
            .map(|arg| format!("_{arg}").replace(|c: char| !c.is_ascii_alphanumeric(), "_"))
            .collect();
        let name = format!("{}{suffix}", tcx.item_name(method));
        let owner = trait_name(tcx, tr);
        self.operations.push(Operation {
            owner: tr,
            method,
            declaration: format!("fn {name}({}) -> {result}", params.join(", ")),
            name: name.clone(),
            arg_count: args.len(),
            fallible: wrapper.is_some(),
        });
        let mut call = format!("{owner}.{name}({})", values.join(", "));
        if !input_self && output_self {
            let implementor = self.program.functions[&self.key]
                .traits
                .iter()
                .find(|(owner, _)| *owner == tr)
                .and_then(|(_, index)| {
                    let param = tcx.generics_of(self.id).param_at(*index as usize, tcx);
                    Some(if param.name == rustc_span::kw::SelfUpper {
                        "BaSelf".into()
                    } else {
                        ident(param.name)
                    })
                })
                .ok_or("uninferable static trait operation")?;
            let local = self.unique_local(format!("baTrait{}", e.hir_id.local_id.as_u32()));
            let annotated = replace_self_type(&result, &implementor);
            call = format!("{{ let {local}: {annotated} = {call}; {local} }}");
        }
        if capture {
            wrapper.ok_or("non-Result call")?;
            return Ok(call);
        }
        if wrapper.is_some() {
            return Ok(format!(
                "(match {call} {{ .Ok(baOk) => baOk, .Err(baErr) => {{ fail baErr }} }})"
            ));
        }
        Ok(call)
    }
}
