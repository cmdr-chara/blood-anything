use super::*;
use crate::program::{NestedProjection, NestedWitness, projected_slice_field};
use crate::types::{associated_types, projection_name};
use hir::intravisit::Visitor;

// Blood cannot write through a slice returned by a trait operation. Pass
// the lexical uses to the operation so they run on the original field.
pub(super) struct SliceScope {
    pub end: usize,
    start: usize,
    call: String,
}

impl SliceScope {
    pub fn finish(self, lines: &mut Vec<String>) {
        let body = block(&lines.split_off(self.start));
        lines.push(format!("{}{body} }})", self.call));
    }
}

#[derive(Default)]
struct Uses {
    keys: HashSet<hir::HirId>,
    escape: bool,
}

impl<'tcx> Visitor<'tcx> for Uses {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            E::Path(hir::QPath::Resolved(_, path)) => {
                if let Res::Local(id) = path.res {
                    self.keys.insert(id);
                }
            }
            E::Closure(..)
            | E::Ret(..)
            | E::Break(..)
            | E::Continue(..)
            | E::Yield(..)
            | E::Loop(..)
            | E::Become(..) => self.escape = true,
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Concrete callers must resolve the dependency method themselves.
    // The associated element may occur only inside the body, not in
    // the signature. Scan the typed subscripts independently of worklist order.
    pub(super) fn indexed_slice_owner(
        &self,
        target: DefId,
        args: ty::GenericArgsRef<'tcx>,
        actual: Ty<'tcx>,
    ) -> bool {
        let Some(body) = self.tcx.hir_maybe_body_owned_by(target.expect_local()) else {
            return false;
        };
        let check = self.tcx.typeck_body(body.id());
        check.node_types().items().any(|(local_id, ty)| {
            let ty::Alias(_, item) = ty.kind() else {
                return false;
            };
            let ty::AliasTyKind::Projection { def_id } = item.kind else {
                return false;
            };
            if def_id.is_local()
                || item.args.len() != 1
                || !matches!(item.args.type_at(0).kind(), ty::Param(p)
                    if args.get(p.index as usize).and_then(|arg| arg.as_type()) == Some(actual))
            {
                return false;
            }
            let id = hir::HirId {
                owner: check.hir_owner,
                local_id,
            };
            let hir::Node::Expr(Expr {
                kind: E::Index(base, index, _),
                ..
            }) = self.tcx.hir_node(id)
            else {
                return false;
            };
            matches!(base.kind, E::MethodCall(_, _, [], _))
                && check.expr_ty(index) == self.tcx.types.usize
                && check.type_dependent_def_id(id).is_none()
                && matches!(check.expr_ty(base).kind(), ty::Ref(_, slice, _)
                    if matches!(slice.kind(), ty::Slice(element) if element == ty))
                && check
                    .type_dependent_def_id(base.hir_id)
                    .and_then(|method| self.tcx.trait_of_assoc(method))
                    == Some(self.tcx.parent(def_id))
        })
    }

    // Fuse a dependency's slice borrow with a single builtin subscript.
    // The witness copies one element out or writes it in place, so neither
    // a generic view nor a mutable loan crosses the operation boundary.
    pub(super) fn projected_slice_index(
        &mut self,
        place: &'tcx Expr<'tcx>,
        rhs: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Index(base, index, _) = place.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, receiver, [], _) = base.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(base.hir_id) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let Some(owner) = tcx.trait_of_assoc(method) else {
            return Ok(None);
        };
        let element = self.check.hir_results().expr_ty(place);
        let ty::Alias(_, item) = element.kind() else {
            return Ok(None);
        };
        let ty::AliasTyKind::Projection { def_id } = item.kind else {
            return Ok(None);
        };
        let source = item.args.type_at(0);
        let ty::Param(param) = *source.kind() else {
            return Ok(None);
        };
        let mode = if rhs.is_some() {
            hir::Mutability::Mut
        } else {
            hir::Mutability::Not
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if owner.is_local()
            || self.check.type_dependent_def_id(place.hir_id).is_some()
            || !self.check.expr_adjustments(place).is_empty()
            || tcx.parent(def_id) != owner
            || item.args.len() != 1
            || tcx.generics_of(method).count() != 1
            || self.check.hir_results().node_args(base.hir_id).type_at(0) != source
            || !self.trait_bound_proven(owner, source)
            || track_caller(tcx, method)
            || !tcx.type_is_copy_modulo_regions(env, source)
            || !tcx.type_is_copy_modulo_regions(env, element)
            || !self.builtin_index(base, index)
            || self.expr_local(receiver).is_none()
            || self.check.hir_results().expr_ty(receiver).peel_refs() != source
            || !matches!(self.check.hir_results().expr_ty(base).kind(), ty::Ref(_, slice, m)
                if *m == mode && matches!(slice.kind(), ty::Slice(t) if *t == element))
        {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([input], ty::Ref(out, _, _)) if matches!(input.kind(),
                    ty::Ref(region, t, m) if *m == mode && t.is_param(0) && region == out))
        {
            return Ok(None);
        }
        // The slice method precedes the index in Rust. Only an inert
        // subscript may move across the dispatch into the witness.
        if !(self.fixed_local(index) || matches!(index.kind, E::Lit(_))) {
            return Err("effectful projected slice index".into());
        }
        // Concrete reads already go through the regular MIR call lowering.
        if self.key.args.is_some() && rhs.is_none() {
            return Ok(None);
        }
        let name = format!(
            "BaIndex_{}_{}",
            crate::types::trait_name(tcx, owner),
            ident(tcx.item_name(method))
        );
        let parameter = type_param_name(param.name, param.index);
        let actual = self.check.expr_ty(place);
        let rendered = self.ty(actual)?;
        let at = self.expr(index)?;
        let (operation, code) = if let Some(rhs) = rhs {
            // Rust evaluates the RHS before borrowing the assignment target.
            let value = self.unique_local(format!("baAssigned{}", place.hir_id.local_id.as_u32()));
            let mut lines = vec![format!("let {value}: {rendered} = {}", self.value(rhs)?)];
            let target = self
                .exclusive_place(receiver, &mut lines)?
                .ok_or("projected slice owner")?;
            if self.key.args.is_some() {
                let (implementation, args) =
                    self.resolved(method, self.check.node_args(base.hir_id));
                if implementation == method || !actual.is_primitive() || wide_int(actual) {
                    return Err("unproven specialized slice operation".into());
                }
                let field = self.mir_mut_slice_place(implementation, args, target)?;
                lines.push(format!("{field}[{at}] = {value}"));
                return Ok(Some(block(&lines)));
            }
            self.guard_effects += 1;
            self.storable.insert(parameter.clone());
            lines.push(format!("{name}.put(mut {target}, {at}, move {value})"));
            (
                "fn put(mut arg0: Self, at: u64, move value: T) -> ()",
                block(&lines),
            )
        } else {
            let source = self.expr(receiver)?;
            (
                "fn get(arg0: Self, at: u64) -> T from {}",
                format!("{name}.get({source}, {at})"),
            )
        };
        self.owned_slice_bounds
            .insert((parameter, format!("{name}<{rendered}>")));
        self.program.types.witness_declarations.borrow_mut().insert(
            name.clone(),
            format!("pub trait {name}<T> {{ {operation} }}"),
        );
        Ok(Some(code))
    }

    pub(super) fn projected_slice_scope(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        start: usize,
    ) -> Result<Option<SliceScope>, String> {
        let E::MethodCall(_, receiver, [], _) = init.kind else {
            return Ok(None);
        };
        let ty::Ref(_, slice, hir::Mutability::Mut) = *self.check.hir_results().expr_ty(init).kind() else {
            return Ok(None);
        };
        let ty::Slice(element) = *slice.kind() else {
            return Ok(None);
        };
        let Some((projection, root)) = NestedProjection::from_type(element) else {
            return Ok(None);
        };
        if projection.prefix.is_some() {
            return Ok(None);
        }
        let ty::Alias(_, item) = element.kind() else {
            return Ok(None);
        };
        let ty::AliasTyKind::Projection { def_id } = item.kind else {
            return Ok(None);
        };
        let method = self
            .check
            .type_dependent_def_id(init.hir_id)
            .ok_or("slice method")?;
        let tcx = self.tcx;
        let owner = tcx.parent(def_id);
        let actual = self.check.expr_ty(receiver);
        let E::Path(hir::QPath::Resolved(_, path)) = receiver.kind else {
            return Ok(None);
        };
        let Res::Local(local) = path.res else {
            return Ok(None);
        };
        if tcx.trait_of_assoc(method) != Some(owner)
            || !owner.is_local()
            || tcx.generics_of(method).count() != 1
            || associated_types(tcx, owner) != [def_id]
            || item.args.type_at(0) != self.check.hir_results().expr_ty(receiver)
            || !matches!(self.check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, inner, hir::Mutability::Mut) if *inner == actual)
            || self.origins.contains_key(&local)
            || track_caller(tcx, method)
        {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        if !matches!((sig.inputs(), sig.output().kind()),
            ([input], ty::Ref(region, _, hir::Mutability::Mut))
                if matches!(input.kind(), ty::Ref(source, _, hir::Mutability::Mut) if source == region))
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !tcx.type_is_copy_modulo_regions(env, element)
            || !tcx.type_is_copy_modulo_regions(env, self.check.hir_results().expr_ty(receiver))
            || !b.stmts[..index].iter().any(|stmt| matches!(stmt.kind, StmtKind::Let(binding)
                if matches!(binding.pat.kind, PatKind::Binding(hir::BindingMode::MUT, id, _, None) if id == local)))
        {
            return Err("projected slice requires owned Copy local".into());
        }
        // Find the last use. A local defined inside the continuation cannot
        // be used after it; abrupt transfers cannot cross its boundary.
        let mut later = Uses::default();
        if let Some(tail) = b.expr {
            later.visit_expr(tail);
        }
        if later.keys.contains(&key) || later.escape {
            return Err("escaping projected slice".into());
        }
        let mut end = None;
        for (i, stmt) in b.stmts.iter().enumerate().skip(index + 1).rev() {
            let mut uses = Uses::default();
            uses.visit_stmt(stmt);
            if uses.escape {
                return Err("projected slice control flow".into());
            }
            if end.is_none() && !uses.keys.contains(&key) {
                later.keys.extend(uses.keys);
                continue;
            }
            end.get_or_insert(i);
            if uses.keys.iter().any(|&id| {
                id != key
                    && (id == local
                        || !tcx.type_is_copy_modulo_regions(env, self.check.hir_results().node_type(id)))
            }) {
                return Err("projected slice capture".into());
            }
            match stmt.kind {
                StmtKind::Let(binding)
                    if binding.els.is_none()
                        && let PatKind::Binding(hir::BindingMode::NONE, id, _, None) =
                            binding.pat.kind
                        && !later.keys.contains(&id)
                        && tcx.type_is_copy_modulo_regions(
                            env,
                            self.check.hir_results().pat_ty(binding.pat),
                        ) => {}
                StmtKind::Semi(expr)
                    if let E::Assign(lhs, _, _) = expr.kind
                        && let E::Index(base, _, _) = lhs.kind
                        && self.place_root(base) == Some(key) => {}
                _ => return Err("unsupported projected slice use".into()),
            }
        }
        let end = end.ok_or("unused projected slice")? + 1;
        self.slice_owners.insert(local);
        if self.key.args.is_some() {
            let (target, _) = self.resolved(method, self.check.node_args(init.hir_id));
            if target == method || projected_slice_field(tcx, target).is_none() {
                return Err("unproven specialized slice operation".into());
            }
        }
        let witness = NestedWitness {
            path: projection,
            index: root,
            slice: Some(method),
        };
        let parameter = self.ty(self.check.instantiate(element))?;
        let name = "with_slice".to_owned();
        let field = projection_name(tcx, "Self", def_id);
        let declaration = format!("fn {name}(mut arg0: Self, action: (mut [{field}]) -> ()) -> ()");
        let receiver_type = self.ty(actual)?;
        let slot = self.local_name(key);
        let value = self.expr(receiver)?;
        let call = format!(
            "{}.{name}<{receiver_type}>(mut {value}, {{ (mut {slot}: [{parameter}]) -> () => ",
            witness.name(tcx)
        );
        self.operations.push(Operation {
            owner,
            method,
            name,
            declaration,
            result: "()".into(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            concrete_witness: false,
            byte_buffer_args: Vec::new(),
            nested_witness: Some(witness),
        });
        Ok(Some(SliceScope { end, start, call }))
    }
}
