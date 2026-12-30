//! Reborrow a field of a live holder, then invoke a resolved
//! method on that same object. Fields of different adapters can
//! share a method provider. Only the projection knows the outer record.
use super::dynamic_field::identity;
use super::rc_dispatch::{parameter, scalar};
use super::*;
use crate::program::builtin_reborrow;
use crate::types::Types;

#[derive(PartialEq)]
struct Borrowed {
    index: usize,
    record: DefId,
    mode: hir::Mutability,
}

pub(crate) struct FieldDispatch {
    borrowed: Vec<Borrowed>,
    owner: DefId,
    field: DefId,
    method: DefId,
    exclusive: bool,
    io_result: bool,
    arguments: Vec<usize>,
    forward: Option<(DefId, hir::HirId)>,
}

// Keep the invocation boundary free of escaping borrows, user drops and
// partial records. Scalar aggregates include options and fallible results.
fn plain<'tcx>(types: &Types<'tcx>, value: Ty<'tcx>, depth: usize) -> bool {
    if depth > 12 {
        return false;
    }
    let member = |t| plain(types, t, depth + 1);
    match *value.kind() {
        ty::Tuple(fields) => fields.iter().all(member),
        ty::Array(element, _) => scalar(element),
        ty::Adt(def, args)
            if !def.is_union()
                && !def.has_dtor(types.tcx)
                && !types.is_partial_view(value)
                && (types.option_payload(value).is_some()
                    || result_parts(types.tcx, value).is_some()
                    || (args.is_empty() && types.tcx.visibility(def.did()).is_public())) =>
        {
            def.all_fields()
                .all(|f| f.vis.is_public() && member(f.ty(types.tcx, args).skip_normalization()))
        }
        _ => scalar(value),
    }
}

// Forward writes into the caller's storage. No handle for a buffer may
// escape the method or substitute for a second parameter.
fn buffer<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty::Ref(region, inner, hir::Mutability::Mut) = *ty.kind() else {
        return false;
    };
    !region.is_static()
        && match *inner.kind() {
            ty::Slice(item) => item == types.tcx.types.u8,
            ty::Adt(def, args) => {
                types.tcx.is_lang_item(def.did(), crate::LangItem::String)
                    || (types
                        .vec_element(inner)
                        .is_some_and(|item| item == types.tcx.types.u8)
                        && types.global_allocator(args))
            }
            _ => false,
        }
}

impl FieldDispatch {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        mut body: &'tcx hir::Body<'tcx>,
        receiver: Ty<'tcx>,
        result: Ty<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Ref(_, owner, _) = *receiver.kind() else {
            return None;
        };
        let ty::Adt(def, params) = *owner.kind() else {
            return None;
        };
        let io_result = result_parts(tcx, result).is_some_and(|(ok, err)| {
            plain(types, ok, 0)
                && err
                    .ty_adt_def()
                    .is_some_and(|adt| crate::types::is_io_error(tcx, adt.did()))
        });
        // Only pass complete, copyable values (e.g. positioning enums)
        // alongside a buffer. Keep the original scalar-only ABI elsewhere.
        let value = |t| scalar(t) || (io_result && plain(types, t, 0) && types.is_copy(t));
        if !def.is_struct()
            || !def.did().is_local()
            || params.types().next().is_some()
            || params.consts().next().is_some()
            || result.has_non_region_param()
            || (!io_result && !plain(types, result, 0))
        {
            return None;
        }
        let erase = |t: Ty<'tcx>| tcx.erase_and_anonymize_regions(t);
        let mut seen = HashSet::new();
        let mut forward = None;
        let mut borrowed = Vec::new();
        while seen.insert(body.id()) {
            let check = tcx.typeck_body(body.id());
            let id = body.id().hir_id.owner.def_id;
            let env = ty::TypingEnv::post_analysis(tcx, id);
            let (first, rest) = body.params.split_first()?;
            if erase(check.pat_ty(first.pat)) != erase(receiver) {
                return None;
            }
            let mut buffers = Vec::new();
            let mut loans = Vec::new();
            let mut opaque = false;
            for (offset, param) in rest.iter().enumerate() {
                let t = check.pat_ty(param.pat);
                if io_result && buffer(types, t) {
                    buffers.push(offset + 1);
                    continue;
                }
                if value(t)
                    || (matches!(t.kind(), ty::Param(_)) && tcx.type_is_copy_modulo_regions(env, t))
                {
                    continue;
                }
                let ty::Ref(region, record, mode) = *t.kind() else {
                    return None;
                };
                let ty::Adt(adt, args) = *record.kind() else {
                    return None;
                };
                if region.is_static() || !adt.is_struct() || !args.is_empty() {
                    return None;
                }
                let index = offset + 1;
                opaque |= types.input_type(body, index, t, None).is_err();
                loans.push(Borrowed {
                    index,
                    record: adt.did(),
                    mode,
                });
            }
            if forward.is_none() {
                borrowed = loans;
            } else if borrowed != loans {
                return None;
            }
            if !borrowed.is_empty() && track_caller(tcx, id.to_def_id()) {
                return None;
            }
            let call = super::shared_write::single(body.value)?;
            if !check.expr_adjustments(call).is_empty() || check.expr_ty(call) != result {
                return None;
            }
            if let E::Call(callee, [base, other @ ..]) = call.kind {
                if io_result {
                    return None;
                }
                let E::Path(ref path) = callee.kind else {
                    return None;
                };
                let Res::Def(DefKind::Fn, id) = check.qpath_res(path, callee.hir_id) else {
                    return None;
                };
                if parameter(body, base) != Some(0)
                    || !builtin_reborrow(check.expr_adjustments(base))
                    || track_caller(tcx, id)
                    || other.iter().enumerate().any(|(offset, arg)| {
                        let index = parameter(body, arg);
                        if check.expr_ty(arg).is_ref() {
                            return index != Some(offset + 1)
                                || !builtin_reborrow(check.expr_adjustments(arg))
                                || erase(check.expr_ty_adjusted(arg)) != erase(check.expr_ty(arg));
                        }
                        !check.expr_adjustments(arg).is_empty()
                            || !(index.is_some_and(|i| i > 0) || matches!(arg.kind, E::Lit(_)))
                    })
                {
                    return None;
                }
                forward.get_or_insert((id, base.hir_id));
                body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
                continue;
            }
            let E::MethodCall(_, field, operands, _) = call.kind else {
                return None;
            };
            let E::Field(base, _) = field.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(call.hir_id)?;
            let principal = tcx.trait_of_assoc(method);
            let args = check.node_args(call.hir_id);
            if io_result && (method.is_local() || !borrowed.is_empty()) {
                return None;
            }
            if parameter(body, base) != Some(0)
                || erase(check.expr_ty_adjusted(base)) != erase(owner)
                || !builtin_reborrow(check.expr_adjustments(base))
                || !builtin_reborrow(check.expr_adjustments(field))
                || track_caller(tcx, method)
            {
                return None;
            }
            let slot = &def.non_enum_variant().fields[check.field_index(field.hir_id)];
            if (io_result || principal.is_some())
                && (types.names.contains_key(&def.did())
                    || types
                        .views
                        .get(&def.did())
                        .is_some_and(|v| v.fields.contains_key(&slot.name)))
            {
                return None;
            }
            let instance = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
            let target = check.expr_ty(field).peel_refs();
            if let Some(tr) = principal {
                if !borrowed.is_empty()
                    || !tcx.visibility(tr).is_public()
                    || args.len() != 1
                    || args.type_at(0) != target
                {
                    return None;
                }
                match instance.def {
                    ty::InstanceKind::Virtual(..) if dynamic(target) == Some(tr) => (),
                    ty::InstanceKind::Item(id)
                        if target.ty_adt_def().is_some() && !track_caller(tcx, id) =>
                    {
                        ()
                    }
                    _ => return None,
                }
            } else {
                // A partial snapshot cannot supply an opaque argument. Keep
                // every borrowed record live for this synchronous invocation.
                let owner = tcx.impl_of_assoc(method)?;
                if !(opaque || io_result)
                    || (!io_result && !args.is_empty())
                    || tcx.generics_of(owner).count() != args.len()
                    || !tcx.visibility(method).is_public()
                    || !matches!(instance.def,ty::InstanceKind::Item(id) if id == method)
                    || !matches!(target.kind(),ty::Adt(adt, a) if adt.is_struct() && (io_result || a.is_empty()))
                    || erase(
                        tcx.type_of(owner)
                            .instantiate(tcx, args)
                            .skip_normalization(),
                    ) != erase(target)
                {
                    return None;
                }
            }
            let sig = tcx.instantiate_bound_regions_with_erased(
                tcx.fn_sig(method)
                    .instantiate(tcx, args)
                    .skip_normalization(),
            );
            let (this, inputs) = sig.inputs().split_first()?;
            let ty::Ref(region, object, mode) = *this.kind() else {
                return None;
            };
            if region.is_static()
                || (io_result && !mode.is_mut())
                || object != target
                || erase(*this) != erase(check.expr_ty_adjusted(field))
                || sig.safety().is_unsafe()
                || sig.c_variadic()
                || sig.output() != result
                || operands.len() != inputs.len()
            {
                return None;
            }
            let mut arguments = Vec::new();
            for (operand, &input) in operands.iter().zip(inputs) {
                let index = parameter(body, operand)?;
                if index == 0 || erase(check.expr_ty(operand)) != erase(input) {
                    return None;
                }
                if let ty::Ref(region, _, _) = *input.kind() {
                    if region.is_static()
                        || arguments.contains(&index)
                        || (!buffers.contains(&index)
                            && !borrowed.iter().any(|loan| loan.index == index))
                        || !builtin_reborrow(check.expr_adjustments(operand))
                        || erase(check.expr_ty_adjusted(operand)) != erase(input)
                    {
                        return None;
                    }
                } else if !value(input) || !check.expr_adjustments(operand).is_empty() {
                    return None;
                }
                arguments.push(index);
            }
            if borrowed.iter().any(|loan| !arguments.contains(&loan.index))
                || buffers.iter().any(|index| !arguments.contains(index))
            {
                return None;
            }
            return Some(Self {
                borrowed,
                owner: def.did(),
                field: slot.did,
                method,
                io_result,
                exclusive: mode == hir::Mutability::Mut,
                arguments,
                forward,
            });
        }
        None
    }

    pub(crate) fn argument(&self, types: &Types<'_>, index: usize) -> Option<(String, bool)> {
        let loan = self.borrowed.iter().find(|loan| loan.index == index)?;
        let mode = if loan.mode.is_mut() { "Mut" } else { "Shared" };
        let name = format!("BaArgument{mode}{}", identity(loan.record));
        Some((Self::token(types, name), loan.mode.is_mut()))
    }

    pub(crate) fn input(&self, types: &Types<'_>) -> String {
        Self::token(types, format!("BaTraitHolder{}", identity(self.owner)))
    }

    fn token(types: &Types<'_>, name: String) -> String {
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("pub struct {name} {{ token: u64 }}"));
        name
    }

    pub(super) fn forwards(&self, next: &Self, id: DefId, args: &[&Expr<'_>]) -> bool {
        self.borrowed == next.borrowed
            && self.field == next.field
            && self.method == next.method
            && args
                .first()
                .is_some_and(|a| self.forward == Some((id, a.hir_id)))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn field_dispatch_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        proof: &FieldDispatch,
    ) -> Code {
        if proof.forward.is_some() {
            return self.expr(body.value);
        }
        let function = &self.program.functions[&self.key];
        let mode = if proof.exclusive { "Mut" } else { "Shared" };
        let (lease, mut project, dispatch) =
            if let Some(principal) = self.tcx.trait_of_assoc(proof.method) {
                (
                    format!("BaTrait{mode}{}", identity(principal)),
                    format!("BaProject{mode}{}", identity(proof.field)),
                    format!("BaTraitMethod{}", identity(proof.method)),
                )
            } else {
                let target = self
                    .tcx
                    .impl_of_assoc(proof.method)
                    .ok_or("missing inherent impl")?;
                (
                    format!("BaObject{mode}{}", identity(target)),
                    format!(
                        "BaReborrow{mode}{}Via{}",
                        identity(proof.field),
                        identity(target)
                    ),
                    format!("BaObjectMethod{}", identity(proof.method)),
                )
            };
        let loan = self.unique_local("baLoan".into());
        let mut args = vec![format!("move {loan}")];
        let mut params = vec![format!("move loan: {lease}")];
        for (i, &index) in proof.arguments.iter().enumerate() {
            let (name, ty) = &function.params[index];
            let mode = if function.effects.mutable.contains(&index) {
                "mut "
            } else {
                ""
            };
            args.push(format!("{mode}{name}"));
            params.push(format!("{mode}arg{i}: {ty}"));
        }
        let field = self.tcx.def_path_str(proof.field);
        let method = self.tcx.def_path_str(proof.method);
        let output = &function.output;
        let projection = |name: &str| {
            format!(
                "pub service {name} {{
    // Reborrow {field} from the live holder.
    fn borrow(token: u64) -> {lease};
}}"
            )
        };
        // A single concrete field can implement multiple traits. Keep the
        // original projection for its first lease, and give other traits
        // distinct projections returning their own linear ticket types.
        // Qualify I/O projections up front so adding an earlier method
        // cannot rename an existing projection.
        if let Some(principal) = self.tcx.trait_of_assoc(proof.method)
            && (proof.io_result
                || self
                    .program
                    .types
                    .witness_declarations
                    .borrow()
                    .get(&project)
                    .is_some_and(|existing| *existing != projection(&project)))
        {
            project.push_str(&format!("Via{}", identity(principal)));
        }
        let declarations = [
            (
                &lease,
                format!("pub linear struct {lease} {{ ticket: u64 }}"),
            ),
            (&project, projection(&project)),
            (
                &dispatch,
                format!(
                    "pub service {dispatch} {{
    // Invoke {method} and release the reborrow on return or unwind.
    fn invoke({}) -> {output};
}}",
                    params.join(", ")
                ),
            ),
        ];
        for (name, decl) in declarations {
            if self.unique_local(name.clone()) != *name
                || self
                    .program
                    .types
                    .witness_declarations
                    .borrow_mut()
                    .entry(name.clone())
                    .or_insert_with(|| decl.clone())
                    != &decl
            {
                return Err("conflicting trait projection service".into());
            }
        }
        self.effects
            .needs
            .extend([project.clone(), dispatch.clone()]);
        Ok(format!(
            "{{ let {loan}: {lease} = move {project}.borrow({}.token)\n    {dispatch}.invoke({}) }}",
            function.params[0].0,
            args.join(", ")
        ))
    }
}
