//! Preserve a Rust HashMap traversal without assuming a Blood bucket order.
//! The caller supplies (owner, Rust keys). The shared getter must be a
//! projection of the owner's sole field. Only iterate the getter's result
//! directly, or its keys via an immutable local. Materialize returned text
//! as owned data so a reference to the temporary entry cannot escape.
use super::*;
use crate::program::{builtin_reborrow, direct_tail, local_path_binding};
use crate::types::{Types, owned_chain::binding};

pub(crate) enum MapVisit {
    Keys(hir::HirId),
    Entries(hir::HirId),
    Forward,
}

fn resolved_local<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    call: &Expr<'tcx>,
) -> Option<&'tcx hir::Body<'tcx>> {
    let id = match call.kind {
        E::MethodCall(..) => {
            let id = check.type_dependent_def_id(call.hir_id)?;
            if tcx.trait_of_assoc(id).is_some() {
                let env = ty::TypingEnv::post_analysis(tcx, call.hir_id.owner.def_id);
                ty::Instance::try_resolve(tcx, env, id, check.node_args(call.hir_id))
                    .ok()??
                    .def_id()
            } else {
                id
            }
        }
        E::Call(fun, _) if matches!(fun.kind, E::Path(_)) => {
            let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
                return None;
            };
            id
        }
        _ => return None,
    };
    tcx.hir_maybe_body_owned_by(id.as_local()?)
}

impl MapVisit {
    pub(crate) fn prove<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        input: Ty<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, owner, hir::Mutability::Not) = *input.kind() else {
            return None;
        };
        let tcx = types.tcx;
        let map = if output.is_bool() {
            Some(Self::owner_map(types, owner)?)
        } else if Self::rows(types, output) {
            None
        } else {
            return None;
        };
        let prove_body = |callee| match map {
            Some(map) => Self::source(tcx, callee, owner, map).map(Self::Keys),
            None => Self::entries(types, callee, owner).map(Self::Entries),
        };
        if let Some(visit) = prove_body(body) {
            return Some(visit);
        }
        let call = direct_tail(body.value)?;
        let arg = match call.kind {
            E::Call(_, [arg]) | E::MethodCall(_, arg, [], _) => arg,
            _ => return None,
        };
        let check = tcx.typeck_body(body.id());
        if local_path_binding(check, arg)? != binding(body.params[0].pat)?
            || !builtin_reborrow(check.expr_adjustments(arg))
        {
            return None;
        }
        prove_body(resolved_local(tcx, check, call)?)?;
        Some(Self::Forward)
    }

    fn owner_map<'tcx>(types: &Types<'tcx>, owner: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.did().is_local() || !def.is_struct() || def.has_dtor(types.tcx) || !args.is_empty()
        {
            return None;
        }
        let [field] = &def.non_enum_variant().fields.raw[..] else {
            return None;
        };
        let tcx = types.tcx;
        let map = field.ty(tcx, args).skip_normalization();
        let ty::Adt(_, params) = *map.kind() else {
            return None;
        };
        if !types.hash_map(map)
            || !params
                .type_at(0)
                .ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::String))
            || types.borrowed(map)
            || !types.snapshot_cloneable_data(owner)
        {
            return None;
        }
        Some(map)
    }

    fn rows<'tcx>(types: &Types<'tcx>, output: Ty<'tcx>) -> bool {
        let Some(item) = types.vec_element(output) else {
            return false;
        };
        let ty::Tuple(fields) = item.kind() else {
            return false;
        };
        fields.len() >= 2 && fields.iter().all(|field| {
            field.is_integral() || matches!(field.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                if inner.ty_adt_def().is_some_and(|def| types.tcx.is_lang_item(def.did(), crate::LangItem::String)))
        }) && types.borrowed(output) && types.snapshot_borrowed_output(output)
    }

    // A default method has an abstract Self. Check every local implementation
    // of its getter against the same field and reject blanket impls.
    pub(super) fn entries<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: Ty<'tcx>,
    ) -> Option<hir::HirId> {
        let tcx = types.tcx;
        let [param] = body.params else { return None };
        let check = tcx.typeck_body(body.id());
        if !Self::rows(types, check.expr_ty(body.value)) {
            return None;
        }
        let id = body.value.hir_id.owner.def_id.to_def_id();
        let tr = tcx.trait_of_assoc(id)?;
        if !tr.is_local() || tcx.generics_of(id).count() != 1 || !tcx.defaultness(id).has_value() {
            return None;
        }
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [init, walk] = block.stmts else {
            return None;
        };
        let StmtKind::Let(local) = init.kind else {
            return None;
        };
        if local_path_binding(check, block.expr?)? != binding(local.pat)? {
            return None;
        }
        let source = Self::loop_source(walk)?;
        let E::MethodCall(_, receiver, [], _) = source.kind else {
            return None;
        };
        let getter = check.type_dependent_def_id(source.hir_id)?;
        let ty::Ref(_, map, hir::Mutability::Not) = *check.expr_ty(source).kind() else {
            return None;
        };
        if tcx.trait_of_assoc(getter) != Some(tr)
            || !types.hash_map(map)
            || local_path_binding(check, receiver)? != binding(param.pat)?
            || !builtin_reborrow(check.expr_adjustments(receiver))
            || !check.expr_adjustments(source).is_empty()
        {
            return None;
        }
        let mut found = false;
        for imp in tcx.all_impls(tr) {
            if !imp.is_local() || tcx.generics_of(imp).count() != 0 {
                return None;
            }
            let actual = tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization()
                .self_ty();
            if Self::owner_map(types, actual)? != map {
                return None;
            }
            let target = tcx
                .impl_item_implementor_ids(imp)
                .get(&getter)?
                .as_local()?;
            Self::prove_projection(tcx, tcx.hir_maybe_body_owned_by(target)?, actual, map)?;
            found |= actual == owner || matches!(owner.kind(), ty::Param(_));
        }
        found.then_some(source.hir_id)
    }

    fn loop_source<'tcx>(statement: &'tcx hir::Stmt<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let mut current = match statement.kind {
            StmtKind::Expr(expr) | StmtKind::Semi(expr) => expr,
            _ => return None,
        };
        while let E::DropTemps(inner) = current.kind {
            current = inner;
        }
        let E::Match(head, _, MatchSource::ForLoopDesugar) = current.kind else {
            return None;
        };
        let E::Call(_, [source]) = head.kind else {
            return None;
        };
        Some(source)
    }

    fn prove_projection<'tcx>(
        tcx: TyCtxt<'tcx>,
        getter: &'tcx hir::Body<'tcx>,
        owner: Ty<'tcx>,
        map: Ty<'tcx>,
    ) -> Option<()> {
        let (root, tail) = crate::types::views::getter_tail(getter)?;
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field) = tail.kind else {
            return None;
        };
        let E::Field(base, _) = field.kind else {
            return None;
        };
        let check = tcx.typeck_body(getter.id());
        (check.expr_ty_adjusted(base) == owner
            && check.expr_ty(field) == map
            && local_path_binding(check, base)? == root
            && builtin_reborrow(check.expr_adjustments(base))
            && builtin_reborrow(check.expr_adjustments(tail)))
        .then_some(())
    }

    fn source<'tcx>(
        tcx: TyCtxt<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: Ty<'tcx>,
        map: Ty<'tcx>,
    ) -> Option<hir::HirId> {
        let [param] = body.params else { return None };
        let check = tcx.typeck_body(body.id());
        if check.pat_ty(param.pat).peel_refs() != owner {
            return None;
        }
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let root = binding(param.pat)?;
        let mut tables = HashSet::new();
        for statement in block.stmts {
            match statement.kind {
                StmtKind::Let(local) => {
                    let Some(call) = local.init else { continue };
                    let E::MethodCall(_, receiver, [], _) = call.kind else {
                        continue;
                    };
                    if !matches!(check.expr_ty(call).kind(), ty::Ref(_, target, hir::Mutability::Not) if *target == map)
                    {
                        continue;
                    }
                    if !matches!(
                        local.pat.kind,
                        PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                    ) || local_path_binding(check, receiver)? != root
                        || !builtin_reborrow(check.expr_adjustments(receiver))
                        || !check.expr_adjustments(call).is_empty()
                    {
                        return None;
                    }
                    let getter = resolved_local(tcx, check, call)?;
                    Self::prove_projection(tcx, getter, owner, map)?;
                    tables.insert(binding(local.pat)?);
                }
                StmtKind::Expr(_) | StmtKind::Semi(_) => {
                    let Some(source) = Self::loop_source(statement) else {
                        continue;
                    };
                    let E::MethodCall(_, table, [], _) = source.kind else {
                        continue;
                    };
                    if tables.contains(&local_path_binding(check, table)?)
                        && builtin_reborrow(check.expr_adjustments(table))
                        && check
                            .type_dependent_def_id(source.hir_id)
                            .is_some_and(|id| tcx.item_name(id).as_str() == "keys")
                    {
                        return Some(source.hir_id);
                    }
                }
                _ => {}
            }
        }
        None
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn map_visit_body(&mut self, body: &'tcx hir::Body<'tcx>, visit: &MapVisit) -> Code {
        let function = &self.program.functions[&self.key];
        if matches!(visit, MapVisit::Forward) {
            let code = self.expr(body.value)?;
            let [call] = self.calls.as_slice() else {
                return Err("map visit requires direct forwarding".into());
            };
            let target = self
                .program
                .functions
                .get(&call.target)
                .ok_or("map visit target")?;
            if !matches!(
                target.map_visit,
                Some(MapVisit::Keys(_) | MapVisit::Entries(_))
            ) || target.params[0].1 != function.params[0].1
            {
                return Err("unproven map visit forwarding".into());
            }
            return Ok(code);
        }
        let root = binding(body.params[0].pat).ok_or("map visit owner")?;
        self.bindings
            .insert(root, format!("{}.0", function.params[0].0));
        self.expr(body.value)
    }

    pub(super) fn map_visit_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        head: hir::HirId,
        pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Code {
        let entries = matches!(
            self.program.functions[&self.key].map_visit,
            Some(MapVisit::Entries(_))
        );
        let mut lines = Vec::new();
        let table = if entries {
            let table = self.unique_local("baTable".into());
            lines.push(format!("let {table} = {}", self.expr(source)?));
            table
        } else {
            let E::MethodCall(_, receiver, [], _) = source.kind else {
                return Err("map visit receiver".into());
            };
            if !self.inherent_std_call(source, "keys") {
                return Err("unproven map keys iterator".into());
            }
            self.expr(receiver)?
        };
        let keys = format!("{}.1", self.program.functions[&self.key].params[0].0);
        let seen = self.unique_local("baSeen".into());
        let key = self.unique_local("baKey".into());
        let item = self.unique_local("baVisit".into());
        let mut steps = Vec::new();
        if entries {
            let row = self.unique_local("baEntry".into());
            let ty::Adt(_, params) = *self.check.expr_ty(source).peel_refs().kind() else {
                return Err("unproven map payload".into());
            };
            let lookup = format!("(try {table}.get({item})).ok()");
            let value = self.unwrap_option(params.type_at(1), &lookup)?;
            steps.push(format!("let {row} = ({item}.clone(), {value})"));
            self.bind_pattern(pat, &row, &mut steps)?;
        } else {
            self.bind_pattern(pat, &item, &mut steps)?;
        }
        steps.push(self.labeled(head, false, |this| this.expr(body))?);
        // Validate before entering the loop. Even a return on the first
        // key must not allow duplicates, absent keys or a missing suffix.
        lines.extend([
            format!("assert {keys}.len() == {table}.len()"),
            format!("let {seen} = Set.new<str>()"),
            format!(
                "for {key} in {keys} {{\nassert !{seen}.contains({key})\nassert {table}.contains({key})\n{seen}.insert({key}.clone())\n}}"
            ),
            format!("for {item} in {keys} {}", block(&steps)),
        ]);
        Ok(block(&lines))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // A pure projection of the sole map field has the same lifetime and
    // iteration order on repeated reads through a shared parameter.
    pub(super) fn shared_map_projection(
        &self,
        call: &'tcx Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, receiver, [], _) = call.kind else { return None };
        let ty::Ref(_, owner, hir::Mutability::Not) = *self.check.expr_ty(receiver).kind() else {
            return None;
        };
        let map = MapVisit::owner_map(&self.program.types, owner)?;
        if self.check.expr_ty(call).peel_refs() != map
            || !builtin_reborrow(self.check.expr_adjustments(receiver))
        {
            return None;
        }
        let getter = resolved_local(self.tcx, self.check.raw, call)?;
        MapVisit::prove_projection(self.tcx, getter, owner, map)?;
        Some(receiver)
    }
}
