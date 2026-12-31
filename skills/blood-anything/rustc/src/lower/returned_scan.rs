//! A returned Scan owns its cursor, accumulator and captured values. Construct
//! them now, but run the closure only after a successful pull. Neither input
//! nor callback returning None permanently disables subsequent calls to next.
use super::rc_dispatch::scalar;
use super::*;
use crate::program::{Function, local_path_binding};
use crate::types::Types;

pub(crate) struct ReturnedScan<'tcx> {
    site: hir::HirId,
    input_item: String,
    name: String,
    parameter: String,
    prefix: &'tcx [hir::Stmt<'tcx>],
    enumerate: &'tcx Expr<'tcx>,
    source: &'tcx Expr<'tcx>,
    seed: &'tcx Expr<'tcx>,
    step: &'tcx hir::Closure<'tcx>,
    result: Ty<'tcx>,
}

// Only scalar locals and an early Err can precede construction. In particular
// there is no other success exit which could bypass the new cursor ABI.
struct Exits<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
    valid: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for Exits<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Ret(Some(value))
                if let E::Call(fun, [arg]) = value.kind
                    && constructor(self.tcx, self.check, fun, crate::LangItem::ResultErr)
                    && matches!(arg.kind, E::Lit(l) if matches!(l.node, LitKind::Str(..))) => {}
            E::Ret(_) | E::Become(_) | E::Closure(_) => self.valid = false,
            _ => intravisit::walk_expr(self, e),
        }
    }
}

fn constructor(
    tcx: TyCtxt<'_>,
    check: &TypeckResults<'_>,
    fun: &Expr<'_>,
    item: crate::LangItem,
) -> bool {
    matches!(&fun.kind, E::Path(path)
        if matches!(check.qpath_res(path, fun.hir_id),
            Res::Def(DefKind::Ctor(..), id) if tcx.is_lang_item(tcx.parent(id), item)))
}

fn binding(pat: &Pat<'_>) -> Option<hir::HirId> {
    match pat.kind {
        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => Some(key),
        _ => None,
    }
}

impl<'tcx> ReturnedScan<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        key: Key<'tcx>,
        sig: ty::FnSig<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        f: &Function<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let (output, error) = result_parts(tcx, sig.output())?;
        let [input, other @ ..] = sig.inputs() else {
            return None;
        };
        let ty::Param(param) = input.kind() else {
            return None;
        };
        let owner = tcx.lang_items().iterator_trait()?;
        if !key.is_original()
            || sig.safety().is_unsafe()
            || f.error.is_none()
            || !crate::types::shared_str(error)
            || !f.owned.contains(&0)
            || f.generics.len() != 1
            || !f.traits.contains(&(owner, param.index))
            || !other.iter().copied().all(scalar)
            || !body.params.iter().all(|p| binding(p.pat).is_some())
        {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let tail = block.expr?;
        let E::Call(ok, [value]) = tail.kind else {
            return None;
        };
        if !constructor(tcx, check, ok, crate::LangItem::ResultOk) {
            return None;
        }
        let (prefix, scan) = if let E::Path(_) = value.kind {
            let (last, prefix) = block.stmts.split_last()?;
            let StmtKind::Let(local) = last.kind else {
                return None;
            };
            if local.els.is_some() || binding(local.pat)? != local_path_binding(check, value)? {
                return None;
            }
            (prefix, local.init?)
        } else {
            (block.stmts, value)
        };
        let E::MethodCall(_, enumerate, [seed, callback], _) = scan.kind else {
            return None;
        };
        let E::MethodCall(_, source, [], _) = enumerate.kind else {
            return None;
        };
        let E::Closure(step) = callback.kind else {
            return None;
        };
        let method = |expr: &Expr<'tcx>, name: &str| {
            check.type_dependent_def_id(expr.hir_id).is_some_and(|id| {
                tcx.trait_of_assoc(id) == Some(owner) && tcx.item_name(id).as_str() == name
            })
        };
        let env = ty::TypingEnv::post_analysis(tcx, key.id);
        let cursor = check.expr_ty(enumerate);
        let result = types.option_payload(check.expr_ty(tcx.hir_body(step.body).value))?;
        let input_item = iter::recv_item(tcx, env, *input)?;
        let hidden = crate::types::reveal_local_iterator(tcx, output);
        if !method(scan, "scan") || !method(enumerate, "enumerate")
            || !matches!(source.kind, E::Path(_))
            || local_path_binding(check, source)? != binding(body.params.first()?.pat)?
            || types.enumerate_inner(cursor)? != *input
            || check.node_args(scan.hir_id).type_at(0) != cursor
            || tcx.erase_and_anonymize_regions(check.expr_ty(scan))
                != tcx.erase_and_anonymize_regions(hidden)
            || ![scan, enumerate, source, seed, callback, value].iter()
                .all(|e| check.expr_adjustments(e).is_empty())
            || !scalar(input_item)
            || !scalar(check.expr_ty(seed)) || !scalar(result)
            // The inferred closure kind may reflect scan's FnMut bound.
            // Every captured root must itself be an immutable scalar slot.
            || !tcx.closure_captures(step.def_id).iter().all(|capture| {
                let root = Some(capture.get_root_variable());
                matches!(capture.info.capture_kind, ty::UpvarCapture::ByValue)
                    && capture.place.projections.is_empty() && scalar(capture.place.base_ty)
                    && (body.params.iter().any(|p| binding(p.pat) == root)
                        || prefix.iter().any(|s| matches!(s.kind, StmtKind::Let(local) if binding(local.pat) == root)))
            })
        {
            return None;
        }
        let mut exits = Exits {
            tcx,
            check,
            valid: true,
        };
        for stmt in prefix {
            match stmt.kind {
                StmtKind::Let(local)
                    if binding(local.pat).is_some()
                        && local.els.is_none()
                        && scalar(check.pat_ty(local.pat))
                        && check.expr_ty(local.init?) == check.pat_ty(local.pat) => {}
                StmtKind::Expr(e) | StmtKind::Semi(e) if matches!(e.kind, E::If(_, _, None)) => {}
                _ => return None,
            }
            intravisit::Visitor::visit_stmt(&mut exits, stmt);
        }
        intravisit::Visitor::visit_expr(&mut exits, seed);
        if !exits.valid {
            return None;
        }
        let name = format!("BaScan_{}", f.name);
        let next = format!("baScanNext_{}", f.name);
        if f.name.starts_with("r#")
            || types
                .names
                .values()
                .any(|other| other == &name || other == &next || other == "BaScanInput")
        {
            return None;
        }
        Some(Self {
            site: tail.hir_id,
            input_item: types.blood(input_item).ok()?,
            name,
            parameter: f.params.first()?.1.clone(),
            prefix,
            enumerate,
            source,
            seed,
            step,
            result,
        })
    }

    pub(crate) fn signature(&self, f: &mut Function<'tcx>) {
        f.output = self.output();
        f.output_constructor = Some(self.site);
        f.generics[0].push_str(&format!(" + BaScanInput<{}>", self.input_item));
    }

    fn output(&self) -> String {
        format!("{}<{}>", self.name, self.parameter)
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn returned_scan(&mut self, plan: &ReturnedScan<'tcx>) -> Code {
        let tcx = self.tcx;
        let f = &self.program.functions[&self.key];
        let mut lines = Vec::new();
        for stmt in plan.prefix {
            match stmt.kind {
                StmtKind::Let(local) => {
                    let name = self.local_name(binding(local.pat).ok_or("scan binding")?);
                    let init = local.init.ok_or("scan initializer")?;
                    lines.push(format!(
                        "let {name}: {} = {}",
                        self.ty(self.check.pat_ty(local.pat))?,
                        self.expr(init)?
                    ));
                }
                StmtKind::Expr(e) | StmtKind::Semi(e) => lines.push(self.expr(e)?),
                _ => return Err("unsupported scan statement".into()),
            }
        }
        // A source can override enumerate. Keep its construction witness
        // and next local to this adapter: adding operations to the shared
        // Iterator marker would invalidate unrelated iterator impls.
        let ty = self.check.expr_ty(plan.enumerate);
        let cursor = self.ty(ty)?;
        let enumerate = self
            .program
            .types
            .external_name(ty.ty_adt_def().ok_or("enumerate cursor type")?.did());
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaScanInput".into(),
            format!(
                "pub trait BaScanInput<A> {{
    fn enumerate(move source: Self) -> {enumerate}<Self>
    fn next(mut source: Self) -> Option<A>
}}"
            ),
        );
        let source = self.expr(plan.source)?;
        let initial = format!("BaScanInput.enumerate(move {source})");
        let local = self.unique_local("baEnumerated".into());
        lines.push(format!("let {local}: {cursor} = {initial}"));
        let seed = self.expr(plan.seed)?;
        let mut fields = vec![
            format!("cursor: {cursor}"),
            format!("state: {}", self.ty(self.check.expr_ty(plan.seed))?),
        ];
        let mut values = vec![format!("cursor: move {local}"), format!("state: {seed}")];
        let mut nested = Lower::new(self.program, self.key);
        nested.effects = Effects::default();
        let this = nested.unique_local("baScan".into());
        let pair = nested.unique_local("baPair".into());
        for (i, capture) in tcx.closure_captures(plan.step.def_id).iter().enumerate() {
            let key = capture.get_root_variable();
            let name = self
                .bindings
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.local_name(key));
            fields.push(format!("capture{i}: {}", self.ty(capture.place.base_ty)?));
            values.push(format!("capture{i}: {name}"));
            nested.bindings.insert(key, format!("{this}.capture{i}"));
        }
        let body = tcx.hir_body(plan.step.body);
        let [acc, item] = body.params else {
            return Err("scan arguments".into());
        };
        let state = format!("{this}.state");
        let mut steps = Vec::new();
        let value = nested.inline_iterator_closure(
            plan.step,
            [(acc.pat, state.as_str()), (item.pat, pair.as_str())],
            &mut steps,
        )?;
        if nested.blocked.is_some()
            || nested.request.is_some()
            || !nested.calls.is_empty()
            || !nested.operations.is_empty()
            || !nested.method_witnesses.is_empty()
            || !nested.prologues.is_empty()
            || !nested.effects.needs.is_empty()
            || !nested.effects.fails.is_empty()
        {
            return Err("unsupported scan callback dependency".into());
        }
        steps.push(value);
        let increment = if tcx.sess.overflow_checks() {
            format!("{this}.cursor.count += 1u64")
        } else {
            format!("{this}.cursor.count = {this}.cursor.count.wrapping_add(1u64)")
        };
        let name = &plan.name;
        let step_name = format!("baScanNext_{}", f.name);
        let output = plan.output();
        let parameter = &plan.parameter;
        let result = self.ty(plan.result)?;
        let declaration = format!(
            "pub struct {name}<{parameter}> {{ {} }}\n\n\
             pub fn {step_name}<{}>(mut {this}: {output}) -> Option<{result}> {{
    let baPulled = match BaScanInput.next(mut {this}.cursor.iter) {{
        .None => return .None,
        .Some(baValue) => baValue,
    }}
    let {pair} = ({this}.cursor.count, baPulled)
    {increment}
    {}
}}",
            fields.join(", "),
            f.generics.join(", "),
            steps.join("\n").replace('\n', "\n    ")
        );
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .insert(name.clone(), declaration);
        lines.push(format!("{output} {{ {} }}", values.join(", ")));
        Ok(block(&lines))
    }
}
