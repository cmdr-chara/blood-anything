use super::*;
use crate::types::{result_parts, trait_name};
use rustc_middle::ty::TypeVisitableExt;

// A Blood trait cannot declare associated types or generic operations. Pass the
// associated types as trait parameters and declare only the operations used,
// with the method arguments fixed by the call site.
#[derive(Clone)]
pub struct Operation {
    pub owner: DefId,
    pub name: String,
    pub declaration: String,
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

    fn call_operation(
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
        let mut params = Vec::new();
        let mut values = Vec::new();
        for (index, (&arg, &ty)) in args.iter().zip(sig.inputs()).enumerate() {
            let place = matches!(arg.kind, E::Path(_) | E::Field(..));
            let value = self.direct_value(arg)?;
            let mapped = if index == 0 && ty.peel_refs() == this {
                "Self".into()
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
        let output = |ty| {
            self.program
                .types
                .in_trait(tr, |types| types.signature_type(ty))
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
            declaration: format!("fn {name}({}) -> {result}", params.join(", ")),
            name: name.clone(),
        });
        let call = format!("{owner}.{name}({})", values.join(", "));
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
