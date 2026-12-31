// Blood bounds attach to parameters, never to a compound Self type such as
// Wrapper<T>. Pass the operations used by a shared chunk transform explicitly
// when the caller can witness them through its component parameter instead.
use super::*;
use crate::types::{associated_types, trait_name};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ComponentKind {
    Constant,
    Read,
    Snapshot,
}

pub(crate) struct ComponentOp {
    pub index: u32,
    pub method: DefId,
    pub kind: ComponentKind,
    pub parameter: (String, String),
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn component_type(&self, tr: DefId, actual: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *actual.kind() else {
            return None;
        };
        if def.did().is_local()
            || tr.is_local()
            || args.len() != 1
            || !def.is_struct()
            || !self.trait_bound_proven(tr, actual)
        {
            return None;
        }
        let elem = args[0].as_type()?;
        if !matches!(elem.kind(), ty::Param(_)) && !elem.is_integral() {
            return None;
        }
        let layout = transparent::transparent_array(tcx, actual)?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if layout.element != elem
            || !tcx.type_is_copy_modulo_regions(env, actual)
            || !tcx.type_is_copy_modulo_regions(env, elem)
        {
            return None;
        }
        let items = associated_types(tcx, tr);
        let [assoc] = items.as_slice() else {
            return None;
        };
        if tcx.generics_of(*assoc).count() != 1 {
            return None;
        }
        let projection = Ty::new_projection_from_args(
            tcx,
            ty::IsRigid::No,
            *assoc,
            tcx.mk_args(&[actual.into()]),
        );
        let normalized = tcx
            .try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(projection))
            .ok()?;
        (normalized == elem).then_some(elem)
    }

    pub(super) fn component_arg(
        &mut self,
        method: DefId,
        owner: Ty<'tcx>,
        kind: ComponentKind,
    ) -> Code {
        let tcx = self.tcx;
        let ty::Param(param) = *owner.kind() else {
            return Err("component parameter".into());
        };
        let tr = tcx.trait_of_assoc(method).ok_or("component trait")?;
        if tcx.generics_of(method).count() != 1 || tr.is_local() {
            return Err("generic component operation".into());
        }
        let fun = &self.program.functions[&self.key];
        let (component, _) = fun
            .projection_sources
            .iter()
            .find(|(_, (owner, index, _))| *owner == tr && *index == param.index)
            .ok_or("component projection")?;
        let wrapper = type_param_name(param.name, param.index);
        let ty = match kind {
            ComponentKind::Constant => {
                let ty = tcx.type_of(method).skip_binder();
                if !ty.is_integral() || wide_int(ty) {
                    return Err("component constant".into());
                }
                self.ty(ty)?
            }
            ComponentKind::Read => {
                let signature = tcx.fn_sig(method).instantiate_identity().skip_binder();
                if !matches!(signature.output().kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(0))
                    || !matches!(signature.inputs(), [arg] if matches!(arg.kind(),
                        ty::Ref(_, inner, hir::Mutability::Not) if matches!(inner.kind(), ty::Slice(elem)
                            if matches!(elem.kind(), ty::Alias(_, alias)
                                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id } if tcx.parent(def_id) == tr)
                                && alias.args.type_at(0).is_param(0)))))
                {
                    return Err("component conversion".into());
                }
                format!("([{component}]) -> {wrapper}")
            }
            ComponentKind::Snapshot => format!("({wrapper}) -> Vec<{component}>"),
        };
        let ops = self.component_ops.as_ref().ok_or("component body")?;
        if let Some(op) = ops
            .iter()
            .find(|op| op.index == param.index && op.method == method && op.kind == kind)
        {
            return Ok(op.parameter.0.clone());
        }
        let name = self.unique_local(format!("baComponentOp{}", ops.len()));
        self.local_names.borrow_mut().used.insert(name.clone());
        self.component_ops.as_mut().unwrap().push(ComponentOp {
            index: param.index,
            method,
            kind,
            parameter: (name.clone(), ty),
        });
        Ok(name)
    }

    pub(super) fn component_arguments(
        &mut self,
        args: ty::GenericArgsRef<'tcx>,
        ops: &[ComponentOp],
        values: &mut Vec<String>,
    ) -> Result<(), String> {
        let tcx = self.tcx;
        for op in ops {
            let tr = tcx.trait_of_assoc(op.method).ok_or("component operation")?;
            let actual = args.type_at(op.index as usize);
            let site = tcx.mk_args(&[actual.into()]);
            let method = ident(tcx.item_name(op.method));
            if let ty::Param(param) = actual.kind() {
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                if !self.program.functions[&self.key]
                    .traits
                    .contains(&(tr, param.index))
                    || !self.trait_bound_proven(tr, actual)
                    || !tcx.type_is_copy_modulo_regions(env, actual)
                {
                    return Err("unproven direct component trait".into());
                }
                let value = match op.kind {
                    ComponentKind::Constant => self.constant_operation(op.method, site)?,
                    ComponentKind::Read => {
                        let sig = tcx.instantiate_bound_regions_with_erased(
                            tcx.fn_sig(op.method)
                                .instantiate(tcx, site)
                                .skip_normalization(),
                        );
                        let input = tcx
                            .try_normalize_erasing_regions(
                                env,
                                ty::Unnormalized::new_wip(sig.inputs()[0]),
                            )
                            .map_err(|_| "unproven component input")?;
                        let wrapper = self.ty(actual)?;
                        let tr = trait_name(tcx, tr);
                        format!(
                            "{{ (baInput: {}) -> {wrapper} => {tr}.{method}<{wrapper}>(baInput) }}",
                            self.ty(input)?
                        )
                    }
                    ComponentKind::Snapshot => return Err("unsupported component snapshot".into()),
                };
                values.push(value);
                continue;
            }
            let elem = self
                .component_type(tr, actual)
                .ok_or("unproven component trait")?;
            let wrapper = self.ty(actual)?;
            let ty::Param(param) = *elem.kind() else {
                let value = match op.kind {
                    ComponentKind::Constant => {
                        let constant = rustc_middle::mir::UnevaluatedConst::new(op.method, site);
                        let value = tcx
                            .const_eval_resolve(
                                ty::TypingEnv::fully_monomorphized(),
                                constant,
                                tcx.def_span(op.method),
                            )
                            .map_err(|_| "unevaluated component constant")?;
                        self.render_constant(tcx.type_of(op.method).skip_binder(), value)?
                    }
                    ComponentKind::Snapshot => self.component_array_snapshot(op.method, site)?,
                    ComponentKind::Read => return Err("unsupported component read".into()),
                };
                values.push(value);
                continue;
            };
            let element = type_param_name(param.name, param.index);
            let (base, _) = wrapper.split_once('<').ok_or("component wrapper")?;
            if wrapper != format!("{base}<{element}>") {
                return Err("erased component".into());
            }
            let name = format!("BaComponent_{}_{}_{}", trait_name(tcx, tr), base, method);
            let (declaration, value) = match op.kind {
                ComponentKind::Constant => (
                    format!("fn get() -> {}", op.parameter.1),
                    format!("{name}.get<{element}>()"),
                ),
                ComponentKind::Read => (
                    format!("fn read(data: [Self]) -> {base}<Self>"),
                    format!(
                        "{{ (baInput: [{element}]) -> {wrapper} => {name}.read<{element}>(baInput) }}"
                    ),
                ),
                ComponentKind::Snapshot => (
                    format!("fn snapshot(p: {base}<Self>) -> Vec<Self>"),
                    format!(
                        "{{ (baValue: {wrapper}) -> Vec<{element}> => {name}.snapshot<{element}>(baValue) }}"
                    ),
                ),
            };
            self.owned_slice_bounds.insert((element, name.clone()));
            self.program.types.witness_declarations.borrow_mut().insert(
                name.clone(),
                format!("pub trait {name} {{ {declaration} }}"),
            );
            values.push(value);
        }
        Ok(())
    }
}
