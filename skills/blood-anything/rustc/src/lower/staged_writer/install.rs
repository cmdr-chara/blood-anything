//! Verify the two assignments to one late-initialized exclusive loan.
//! In particular the installed value, the value borrowed back and the
//! original presence test must all refer to the same slot.
use super::*;

pub(super) struct Install {
    declaration: Id,
    branch: Id,
    source_field: String,
    taken: Id,
    init: Id,
    configure: Id,
    pub(super) fresh: Id,
    pub(super) loan: Id,
    pub(super) call: Id,
    service: String,
}

fn assign<'tcx>(stmt: &'tcx hir::Stmt<'tcx>) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
    let StmtKind::Semi(e) = stmt.kind else {
        return None;
    };
    let E::Assign(lhs, rhs, _) = e.kind else {
        return None;
    };
    Some((lhs, rhs))
}

fn binding<'tcx>(
    stmt: &'tcx hir::Stmt<'tcx>,
    mode: hir::BindingMode,
) -> Option<(Id, Option<&'tcx Expr<'tcx>>)> {
    let StmtKind::Let(local) = stmt.kind else {
        return None;
    };
    let PatKind::Binding(m, k, _, None) = local.pat.kind else {
        return None;
    };
    (local.els.is_none() && m == mode).then_some((k, local.init))
}

impl StagedWriter {
    #[allow(clippy::too_many_arguments)]
    pub(super) fn install<'tcx>(
        &mut self,
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        root: Id,
        source: rustc_span::Symbol,
        target: Ty<'tcx>,
        cached: Id,
        decl: &'tcx hir::Stmt<'tcx>,
        branch: &'tcx hir::Stmt<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: &'tcx Expr<'tcx>,
    ) -> Option<Install> {
        let tcx = types.tcx;
        let check = tcx.typeck_body(body.id());
        let E::Block(hit, None) = yes.kind else {
            return None;
        };
        let E::Block(miss, None) = no.kind else {
            return None;
        };
        let [reuse] = hit.stmts else { return None };
        let [take, open, config, store, lend] = miss.stmts else {
            return None;
        };
        if hit.expr.is_some() || miss.expr.is_some() {
            return None;
        }
        let (loan, None) = binding(decl, hir::BindingMode::NONE)? else {
            return None;
        };
        let (lhs, rhs) = assign(reuse)?;
        let (lhs2, get) = assign(lend)?;
        if loan_path_local(check, lhs) != Some(loan)
            || loan_path_local(check, lhs2) != Some(loan)
            || loan_path_local(check, rhs) != Some(cached)
            || !matches!(check.node_type(loan).kind(),ty::Ref(_,ty,hir::Mutability::Mut) if *ty==target)
            || ceded::sites(tcx, body, cached).len() != 1
        {
            return None;
        }
        self.ignored.extend([lhs.hir_id, lhs2.hir_id, rhs.hir_id]);
        let (taken, Some(take_init)) = binding(take, hir::BindingMode::NONE)? else {
            return None;
        };
        let option = |call: &'tcx Expr<'tcx>, name: &str| {
            let E::MethodCall(_, recv, [], _) = call.kind else {
                return None;
            };
            let method = check.type_dependent_def_id(call.hir_id)?;
            (types.is_option_method(method)
                && tcx.item_name(method).as_str() == name
                && builtin_reborrow(check.expr_adjustments(recv)))
            .then_some(recv)
        };
        let src = option(option(take_init, "unwrap")?, "take")?;
        let E::Field(base, name) = src.kind else {
            return None;
        };
        if loan_path_local(check, base) != Some(root) || name.name != source {
            return None;
        }
        self.uses.insert(base.hir_id);
        let (fresh, Some(init)) = binding(open, hir::BindingMode::MUT)? else {
            return None;
        };
        let E::Match(head, _, MatchSource::TryDesugar(_)) = init.kind else {
            return None;
        };
        let E::Call(_, [map]) = head.kind else {
            return None;
        };
        let E::MethodCall(_, call, [mapping], _) = map.kind else {
            return None;
        };
        let map_id = check.type_dependent_def_id(map.hir_id)?;
        if tcx.crate_name(map_id.krate).as_str() != "core"
            || tcx.trait_of_assoc(map_id).is_some()
            || tcx.item_name(map_id).as_str() != "map_err"
            || !matches!(check.expr_ty(mapping).kind(), ty::FnDef(..))
            || check.expr_ty(init) != target
        {
            return None;
        }
        let E::Call(fun, [value, width, height, palette]) = call.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *check.expr_ty(fun).kind() else {
            return None;
        };
        primitive(tcx, call.hir_id, target, id, args.skip_binder())?;
        if !matches!(fun.kind, E::Path(_))
            || track_caller(tcx, id)
            || tcx.item_name(id).as_str() != "new"
            || loan_path_local(check, value) != Some(taken)
            || ceded::sites(tcx, body, taken).len() != 1
            || !check.expr_adjustments(value).is_empty()
            || !check.expr_adjustments(call).is_empty()
            || !matches!(palette.kind,E::AddrOf(hir::BorrowKind::Ref,hir::Mutability::Not,array) if matches!(array.kind,E::Array([])))
            || !matches!(check.expr_ty_adjusted(palette).kind(),ty::Ref(_,s,hir::Mutability::Not) if matches!(s.kind(),ty::Slice(u) if *u==tcx.types.u8))
        {
            return None;
        }
        for dim in [width, height] {
            let E::Field(local, _) = dim.kind else {
                return None;
            };
            if loan_path_local(check, local).is_none()
                || !check.expr_adjustments(local).is_empty()
                || !check.expr_adjustments(dim).is_empty()
                || check.expr_ty(dim) != tcx.types.u16
            {
                return None;
            }
        }
        let StmtKind::Expr(configure) = config.kind else {
            return None;
        };
        let E::If(_, _, None) = configure.kind else {
            return None;
        };
        let (install, payload) = assign(store)?;
        let E::Call(some, [new]) = payload.kind else {
            return None;
        };
        let E::Path(ref path) = some.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = check.qpath_res(path, some.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), crate::LangItem::OptionSome)
            || loan_path_local(check, new) != Some(fresh)
            || !check.expr_adjustments(new).is_empty()
        {
            return None;
        }
        self.ignored.insert(new.hir_id);
        for slot in [install, option(option(get, "unwrap")?, "as_mut")?] {
            let E::Field(base, _) = slot.kind else {
                return None;
            };
            if loan_path_local(check, base) != Some(root)
                || types.option_payload(check.expr_ty(slot)) != Some(target)
            {
                return None;
            }
            self.uses.insert(base.hir_id);
        }
        let err = encoding_error(types, check.expr_ty(call), target)?;
        let service = format!("BaWriter_{}", types.external_name(id));
        register(
            types,
            &service,
            format!(
                "pub service {service} {{\n    fn invoke(source: u64, width: u16, height: u16) -> std.Result<u64, {err}> from {{}};\n    fn release(token: u64) -> ();\n}}"
            ),
        )?;
        Some(Install {
            declaration: decl.hir_id,
            branch: branch.hir_id,
            source_field: ident(source),
            taken,
            init: init.hir_id,
            configure: configure.hir_id,
            fresh,
            loan,
            call: call.hir_id,
            service,
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn open_writer(
        &mut self,
        plan: &StagedWriter,
        p: &Install,
        e: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Call(_, [_, width, height, _]) = e.kind else {
            return Err("writer arguments".into());
        };
        let service = &p.service;
        let bound = &plan.bound;
        let taken = self.local_name(p.taken);
        self.std_results.insert(e.hir_id);
        self.effects.needs.insert(service.clone());
        // The global palette is the verified empty slice.
        Ok(format!(
            "{service}.invoke({bound}.transfer(move {taken}), {}, {})",
            self.expr(width)?,
            self.expr(height)?
        ))
    }

    pub(in crate::lower) fn writer_step(
        &mut self,
        plan: &StagedWriter,
        id: Id,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let Some(p) = &plan.install else {
            return Ok(false);
        };
        if p.declaration == id {
            return Ok(true);
        }
        if p.branch != id {
            return Ok(false);
        }
        let owner = &self.program.functions[&self.key].params[0].0;
        let live = self.unique_local("baWriterLive".into());
        let cached = self.unique_local("baCached".into());
        let token = self.unique_local("baSource".into());
        let source = &plan.source;
        let slot = &p.source_field;
        let taken = self.local_name(p.taken);
        let fresh = self.local_name(p.fresh);
        let loan = self.local_name(p.loan);
        let service = &p.service;
        let open = self.expr(self.tcx.hir_expect_expr(p.init))?;
        let configure = self.expr(self.tcx.hir_expect_expr(p.configure))?;
        let miss = block(&[
            format!(
                "let {taken}: {source} = match std.mem.replace(mut {owner}.state.{slot}, .None) {{ .Some({token}) => {token}, .None => {{ assert false }} }}"
            ),
            format!("let {fresh}: u64 = {open}"),
            format!("let {live} = true\ndefer {{ if {live} {{ {service}.release({fresh}) }} }}"),
            configure,
            format!("{owner}.writer = .Some({fresh})"),
            format!("{live} = false"),
            fresh,
        ]);
        lines.push(format!("let {loan}: u64 = match {owner}.writer {{ .Some({cached}) => {cached}, .None => {miss} }}"));
        Ok(true)
    }
}
