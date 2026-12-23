use super::*;
use rustc_span::sym;

impl<'tcx> Lower<'_, 'tcx> {
    fn closure(&mut self, expr: &'tcx Expr<'tcx>, names: &[&str], setup: &mut Vec<String>) -> Code {
        let E::Closure(closure) = expr.kind else {
            return Err("iterator callback is not a closure".into());
        };
        let body = self.tcx.hir_body(closure.body);
        // A closure's Err is an iterator item. Inlining it as a Blood failure
        // would instead exit the enclosing function, even for map(...).count().
        if result_parts(self.tcx, self.check.expr_ty(body.value)).is_some() {
            return Err("Result-valued iterator callback".into());
        }
        if body.params.len() != names.len() {
            return Err("closure arity".into());
        }
        // A move closure owns one copy for its entire lifetime. Take it when
        // the adapter is constructed, before any later arguments run.
        let outer = self.bindings.clone();
        for (i, capture) in self.tcx.closure_captures(closure.def_id).iter().enumerate() {
            if capture.is_by_ref() {
                continue;
            }
            let ty = capture.place.base_ty;
            if !capture.place.projections.is_empty() || !ty.is_primitive() {
                return Err("non-scalar iterator capture by value".into());
            }
            let key = capture.get_root_variable();
            let source = outer
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.local_name(key));
            let name = format!("baCapture{}_{i}", expr.hir_id.local_id.as_u32());
            setup.push(format!("let {name}: {} = {source}", self.ty(ty)?));
            self.bindings.insert(key, name);
        }
        for (param, name) in body.params.iter().zip(names) {
            let mut pat = param.pat;
            while let PatKind::Ref(inner, ..) = pat.kind {
                pat = inner;
            }
            match pat.kind {
                PatKind::Binding(_, key, _, None) => {
                    self.bindings.insert(key, (*name).into());
                }
                PatKind::Wild => (),
                _ => return Err("destructuring closure".into()),
            }
        }
        let previous = self.in_closure;
        self.in_closure = true;
        let result = self.expr(body.value);
        self.in_closure = previous;
        self.bindings = outer;
        result
    }

    fn captures_by_value(&self, args: &[Expr<'tcx>]) -> bool {
        args.iter().any(|arg| {
            matches!(arg.kind, E::Closure(c) if self.tcx.closure_captures(c.def_id)
                .iter().any(|capture| !capture.is_by_ref()))
        })
    }

    fn collection(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        before_args: bool,
        setup: &mut Vec<String>,
    ) -> Code {
        // Borrowing an array literal creates a temporary before the callbacks.
        let recv = match recv.kind {
            E::AddrOf(_, _, array) if matches!(array.kind, E::Array(_)) => array,
            _ => recv,
        };
        let ty = self.check.expr_ty(recv);
        let borrowed = self.check.expr_ty_adjusted(recv).is_ref();
        // A plain loop can evaluate its borrow directly, even for adj[v].
        // Iterating an owned Copy array still needs an independent snapshot.
        if !before_args && (borrowed || !ty.is_array()) {
            return self.expr(recv);
        }
        if borrowed && (ty.is_ref() || recv.is_syntactic_place_expr()) {
            // Keep a borrow of the same storage. An index or computed reference
            // could select a different place after evaluating later arguments.
            let mut base = recv;
            while let E::Field(x, _) | E::AddrOf(_, _, x) | E::Unary(UnOp::Deref, x) = base.kind {
                base = x;
            }
            if !matches!(base.kind, E::Path(_)) {
                return Err("computed borrow in iterator source".into());
            }
            return self.expr(recv);
        }
        // Snapshot owned inputs, including Copy arrays that the seed can edit.
        let name = format!("baSource{}", recv.hir_id.local_id.as_u32());
        let mut value = self.expr(recv)?;
        if recv.is_syntactic_place_expr()
            && !self
                .tcx
                .type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), ty)
        {
            value = format!("move {value}");
        }
        setup.push(format!("let {name}: {} = {value}", self.ty(ty)?));
        Ok(name)
    }

    // Peel only compiler-resolved standard adapters. Preserve their order and
    // evaluate each map once, including when the following filter rejects it.
    fn pipeline(
        &mut self,
        x: &'tcx Expr<'tcx>,
        before_args: bool,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Code {
        if let E::MethodCall(_, recv, args, _) = x.kind {
            let id = self
                .check
                .type_dependent_def_id(x.hir_id)
                .ok_or("iterator method")?;
            let op = self.tcx.item_name(id);
            let ty = self.check.expr_ty(recv).peel_refs();
            if !id.is_local()
                && matches!(op.as_str(), "iter" | "iter_mut" | "into_iter")
                && (ty.is_array()
                    || ty.is_slice()
                    || ty
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            {
                let mode = if matches!(
                    self.check.expr_ty_adjusted(recv).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    "mut "
                } else {
                    ""
                };
                let source = self.collection(recv, before_args, setup)?;
                return Ok(format!("{mode}{source}"));
            }
            if self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            {
                let before_args = before_args || self.captures_by_value(args);
                let source = self.pipeline(recv, before_args, setup, steps, item)?;
                match (op.as_str(), args) {
                    ("copied", []) => (),
                    ("map", [f]) => {
                        let mapped = self.closure(f, &[item], setup)?;
                        *item = format!("baMapped{}", x.hir_id.local_id.as_u32());
                        steps.push(format!("let {item} = {mapped}"));
                    }
                    ("filter", [f]) => steps.push(format!(
                        "if !({}) {{ continue }}",
                        self.closure(f, &[item], setup)?
                    )),
                    _ => return Err(format!("iterator adapter {op}")),
                }
                return Ok(source);
            }
        }
        let ty = self.check.expr_ty(x).peel_refs();
        if let ty::Adt(def, _) = ty.kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
            && let E::Struct(_, fields, hir::StructTailExpr::None) = x.kind
        {
            // HIR preserves the written order, even for Range { end, start }.
            // Evaluate both expressions once, then use the named bounds.
            let n = x.hir_id.local_id.as_u32();
            for field in fields {
                let bound = field.ident.name;
                let ty = self.ty(self.check.expr_ty(field.expr))?;
                let value = self.expr(field.expr)?;
                setup.push(format!("let baRange{n}_{bound}: {ty} = {value}"));
            }
            return Ok(format!("baRange{n}_start..baRange{n}_end"));
        }
        if let E::Call(fun, [lo, hi]) = x.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self
                .tcx
                .is_lang_item(id, crate::LangItem::RangeInclusiveNew)
        {
            let n = x.hir_id.local_id.as_u32();
            let ty = self.ty(self.check.expr_ty(lo))?;
            setup.push(format!("let baRange{n}_start: {ty} = {}", self.expr(lo)?));
            setup.push(format!("let baRange{n}_end: {ty} = {}", self.expr(hi)?));
            return Ok(format!("baRange{n}_start..=baRange{n}_end"));
        }
        if ty.is_array()
            || ty.is_slice()
            || ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
        {
            let mode = if matches!(
                self.check.expr_ty(x).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                "mut "
            } else {
                ""
            };
            return Ok(format!("{mode}{}", self.collection(x, before_args, setup)?));
        }
        Err(format!("iterator source {ty}"))
    }

    pub(super) fn reduce(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let n = e.hir_id.local_id.as_u32();
        let binder = format!("baItem{n}");
        let acc = format!("baAcc{n}");
        let mut item = binder.clone();
        let mut steps = Vec::new();
        let mut setup = Vec::new();
        let before_args = name == "fold" || self.captures_by_value(args);
        let source = self.pipeline(recv, before_args, &mut setup, &mut steps, &mut item)?;
        let ty = self.ty(self.check.expr_ty(e))?;
        let mut captures = Vec::new();
        let (init, update) = match (name, args) {
            ("sum", []) => ("0".into(), format!("{acc} += {item}")),
            ("product", []) => ("1".into(), format!("{acc} *= {item}")),
            ("count", []) => ("0".into(), format!("{acc} += 1")),
            ("fold", [init, f]) => (
                self.expr(init)?,
                format!(
                    "{acc} = {}",
                    self.closure(f, &[&acc, &item], &mut captures)?
                ),
            ),
            ("any" | "all", [f]) => {
                let flag = name == "all";
                let test = self.closure(f, &[&item], &mut captures)?;
                (
                    flag.to_string(),
                    format!(
                        "if ({test}) == {} {{\n    {acc} = {}\n    break\n}}",
                        !flag, !flag
                    ),
                )
            }
            _ => return Err(format!("iterator terminal {name}")),
        };
        steps.push(update);
        setup.push(format!("let {acc}: {ty} = {init}"));
        setup.extend(captures);
        setup.extend([format!("for {binder} in {source} {}", block(&steps)), acc]);
        Ok(block(&setup))
    }

    pub(super) fn for_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Code {
        // rustc expands for to match IntoIterator::into_iter(source) { iter =>
        // loop { match Iterator::next(&mut iter) { None => break, Some(p) => body } } }
        let E::Call(_, [source]) = head.kind else {
            return Err("for source".into());
        };
        let [outer] = arms else {
            return Err("for iterator".into());
        };
        let E::Loop(b, None, LoopSource::ForLoop, _) = outer.body.kind else {
            return Err("labeled for loop".into());
        };
        let [stmt] = b.stmts else {
            return Err("for statements".into());
        };
        let StmtKind::Expr(next) = stmt.kind else {
            return Err("for next".into());
        };
        let E::Match(_, [_, some], MatchSource::ForLoopDesugar) = next.kind else {
            return Err("for arms".into());
        };
        let PatKind::Struct(_, [field], _) = some.pat.kind else {
            return Err("for pattern".into());
        };
        let binder = format!("baItem{}", head.hir_id.local_id.as_u32());
        let mut item = binder.clone();
        let mut steps = Vec::new();
        let mut setup = Vec::new();
        let source = self.pipeline(source, false, &mut setup, &mut steps, &mut item)?;
        let mut pat = field.pat;
        while let PatKind::Ref(inner, ..) = pat.kind {
            pat = inner;
        }
        match pat.kind {
            PatKind::Binding(_, key, _, None) => {
                self.bindings.insert(key, item);
            }
            PatKind::Wild => (),
            _ => return Err("destructuring loop".into()),
        }
        let mut body = self.expr(some.body)?;
        if !steps.is_empty() {
            steps.push(body);
            body = block(&steps);
        }
        let code = format!("for {binder} in {source} {body}");
        if setup.is_empty() {
            return Ok(code);
        }
        setup.push(code);
        Ok(block(&setup))
    }
}
