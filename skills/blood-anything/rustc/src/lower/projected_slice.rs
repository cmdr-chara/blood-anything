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
        let ty::Ref(_, slice, hir::Mutability::Mut) = *self.check.raw.expr_ty(init).kind() else {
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
            || item.args.type_at(0) != self.check.raw.expr_ty(receiver)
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
            || !tcx.type_is_copy_modulo_regions(env, self.check.raw.expr_ty(receiver))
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
                        || !tcx.type_is_copy_modulo_regions(env, self.check.raw.node_type(id)))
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
                            self.check.raw.pat_ty(binding.pat),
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
