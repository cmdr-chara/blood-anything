//! Construct a single enum variant owning a newly unsized Rc. The host
//! retains the concrete Rust values, including Drop glue and vtable. Blood
//! owns each intermediate ticket and transfers it to the next constructor.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::direct_tail;
use crate::types::Types;

pub(crate) struct DynamicOutput<'tcx> {
    variant: DefId,
    concrete: DefId,
    principal: DefId,
    input: Ty<'tcx>,
    // From the innermost constructor out, excluding the final Rc unsize.
    layers: Vec<DefId>,
    forward: Option<(DefId, hir::HirId)>,
}

fn unary<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(DefKind, DefId, &'tcx Expr<'tcx>)> {
    let E::Call(fun, [value]) = expr.kind else {
        return None;
    };
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let Res::Def(kind, id) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    Some((kind, id, value))
}

impl<'tcx> DynamicOutput<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Adt(def, args) = *output.kind() else {
            return None;
        };
        if !def.is_enum()
            || !args.is_empty()
            || def.has_dtor(tcx)
            || !tcx.visibility(def.did()).is_public()
            || types.blood(output).is_ok()
        {
            return None;
        }
        let first = tcx.typeck_body(body.id()).pat_ty(body.params.first()?.pat);
        if first.has_non_region_param()
            || types.borrowed(first)
            || !(scalar(first) || first.ty_adt_def().is_some())
        {
            return None;
        }
        let mut seen = HashSet::new();
        let mut forward = None;
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
            let [p, rest @ ..] = body.params else {
                return None;
            };
            let tail = direct_tail(body.value)?;
            if check.pat_ty(p.pat) != first
                || check.expr_ty(tail) != output
                || !check.expr_adjustments(tail).is_empty()
                || rest
                    .iter()
                    .any(|p| !tcx.type_is_copy_modulo_regions(env, check.pat_ty(p.pat)))
            {
                return None;
            }
            let E::Call(fun, [base, others @ ..]) = tail.kind else {
                return None;
            };
            let E::Path(ref path) = fun.kind else {
                return None;
            };
            if let Res::Def(DefKind::Fn, id) = check.qpath_res(path, fun.hir_id) {
                if parameter(body, base) != Some(0)
                    || !check.expr_adjustments(base).is_empty()
                    || others.iter().any(|e| {
                        !check.expr_adjustments(e).is_empty()
                            || !(matches!(e.kind, E::Lit(_))
                                || parameter(body, e).is_some_and(|i| i > 0))
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let (DefKind::Ctor(..), ctor, rc) = unary(check, tail)? else {
                return None;
            };
            let variant = tcx.parent(ctor);
            let [adj] = check.expr_adjustments(rc) else {
                return None;
            };
            if tcx.parent(variant) != def.did()
                || !matches!(
                    adj.kind,
                    Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize)
                )
            {
                return None;
            }
            let principal = dynamic(types.rc_target(adj.target)?)?;
            let concrete = types.rc_target(check.expr_ty(rc))?;
            let ty::Adt(record, params) = *concrete.kind() else {
                return None;
            };
            if !params.is_empty()
                || !record.is_struct()
                || !tcx.visibility(record.did()).is_public()
                || !tcx.visibility(principal).is_public()
            {
                return None;
            }
            let mut expr = new_argument(tcx, check, rc, sym::Rc)?;
            let mut layers = Vec::new();
            loop {
                if !check.expr_adjustments(expr).is_empty() {
                    return None;
                }
                if parameter(body, expr) == Some(0) {
                    break;
                }
                let (kind, id, child) = unary(check, expr)?;
                let owner = check.expr_ty(expr).ty_adt_def()?;
                match kind {
                    DefKind::Ctor(..)
                        if owner.is_struct()
                            && tcx.parent(id) == owner.did()
                            && tcx.visibility(id).is_public() => {}
                    DefKind::AssocFn => {
                        let item = if types.rc_target(check.expr_ty(expr)).is_some() {
                            sym::Rc
                        } else {
                            sym::RefCell
                        };
                        new_argument(tcx, check, expr, item)?;
                    }
                    _ => return None,
                }
                layers.push(owner.did());
                expr = child;
            }
            layers.reverse();
            return Some(Self {
                variant,
                concrete: record.did(),
                principal,
                input: first,
                layers,
                forward,
            });
        }
        None
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.variant == next.variant
            && self.concrete == next.concrete
            && self.input == next.input
            && self.layers == next.layers
            && args
                .first()
                .is_some_and(|arg| self.forward == Some((id, arg.hir_id)))
    }

    pub(crate) fn linear(&self) -> bool {
        !scalar(self.input)
    }

    fn service(&self) -> String {
        format!(
            "BaConstruct{}For{}Depth{}",
            identity(self.concrete),
            identity(self.variant),
            self.layers.len()
        )
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> Code {
        if !self.linear() {
            return types.blood(self.input);
        }
        let name = format!("{}Input", self.service());
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub linear struct {name} {{ ticket: u64 }}"));
        Ok(name)
    }

    fn object(&self) -> String {
        format!("BaOwnedRc{}", identity(self.variant))
    }

    pub(crate) fn output(&self, types: &Types<'tcx>) -> String {
        let name = format!("BaOwnedVariant{}", identity(self.variant));
        let object = self.object();
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!(
                "pub linear struct {object} {{ ticket: u64 }}\npub linear struct {name} {{ object: {object} }}"
            ));
        name
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn dynamic_output_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &DynamicOutput<'tcx>,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let types = &self.program.types;
        let service = proof.service();
        if self.unique_local(service.clone()) != service {
            return Err("shadowed dynamic constructor service".into());
        }
        let output = proof.output(types);
        let object = proof.object();
        let mut input = proof.input(types)?;
        let mut moved = if proof.linear() { "move " } else { "" };
        let mut arg = self.program.functions[&self.key].params[0].0.clone();
        let mut decls = String::new();
        let mut methods = String::new();
        let mut code = String::from("{\n");
        for (i, &id) in proof.layers.iter().enumerate() {
            let layer = format!("{service}Layer{i}");
            let var = self.unique_local(format!("baLayer{i}"));
            decls.push_str(&format!("pub linear struct {layer} {{ ticket: u64 }}\n"));
            methods.push_str(&format!(
                "    // {}\n    fn wrap{i}({moved}value: {input}) -> {layer};\n",
                self.tcx.def_path_str(id)
            ));
            code.push_str(&format!(
                "    let {var} = {service}.wrap{i}({moved}{arg})\n"
            ));
            input = layer;
            arg = var;
            moved = "move ";
        }
        let decl = format!(
            "{decls}pub service {service} {{
    // Input {}
{methods}    // Rc<{}> -> Rc<dyn {}>, variant {}
    fn allocate({moved}value: {input}) -> {object};
}}",
            proof.input,
            self.tcx.def_path_str(proof.concrete),
            self.tcx.def_path_str(proof.principal),
            self.tcx.def_path_str(proof.variant)
        );
        if types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting dynamic constructor witness".into());
        }
        self.effects.needs.insert(service.clone());
        code.push_str(&format!(
            "    {output} {{ object: move {service}.allocate({moved}{arg}) }}\n}}"
        ));
        Ok(code)
    }
}
