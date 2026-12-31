//! One-shot iterator formatting. A shared Rust receiver owns a Cell, so
//! Blood needs both a mutable receiver and the original, fallible sink.
//! Only expose this ABI when the two writes and both callback sites can be
//! traced all the way back to those parameters.
use super::*;
use crate::LangItem;
use hir::{BindingMode, ExprKind as E, HirId, Mutability, StmtKind as St};
use rustc_span::sym;

mod guard;

pub(crate) enum Plan {
    Guard(guard::Guard),
    Loop {
        cell: String,
        separator: String,
        custom: bool,
    },
    Forward {
        target: DefId,
        style: Option<String>,
    },
}

fn local(pat: &hir::Pat<'_>, mode: BindingMode) -> Option<HirId> {
    match pat.kind {
        PatKind::Binding(m, id, _, None) if m == mode => Some(id),
        _ => None,
    }
}

fn field<'tcx>(
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    root: HirId,
) -> Option<rustc_span::Symbol> {
    let E::Field(base, f) = expr.kind else {
        return None;
    };
    (loan_path_local(check, base)? == root
        && builtin_reborrow(check.expr_adjustments(base))
        && builtin_reborrow(check.expr_adjustments(expr)))
    .then_some(f.name)
}

fn method<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
    name: &str,
    tr: Option<DefId>,
) -> Option<()> {
    let id = check.type_dependent_def_id(expr.hir_id)?;
    (!id.is_local() && tcx.item_name(id).as_str() == name && tcx.trait_of_assoc(id) == tr)
        .then_some(())
}

fn action<'tcx>(stmt: &hir::Stmt<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let St::Semi(expr) = stmt.kind else {
        return None;
    };
    let E::Match(head, _, hir::MatchSource::TryDesugar(_)) = expr.kind else {
        return None;
    };
    let E::Call(_, [call]) = head.kind else {
        return None;
    };
    Some(call)
}

struct Scan<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    owner: HirId,
    sink: HirId,
    result: Ty<'tcx>,
    payload: Ty<'tcx>,
}

impl<'tcx> Scan<'tcx> {
    fn is(&self, expr: &Expr<'tcx>, id: HirId) -> bool {
        loan_path_local(self.check, expr) == Some(id)
            && builtin_reborrow(self.check.expr_adjustments(expr))
    }

    fn field(&self, expr: &Expr<'tcx>) -> Option<String> {
        field(self.check, expr, self.owner).map(ident)
    }

    fn method(&self, expr: &Expr<'tcx>, name: &str, tr: Option<DefId>) -> Option<()> {
        method(self.tcx, self.check, expr, name, tr)
    }

    // Only a literal panic is interchangeable with a failed assertion.
    // In particular a panic with formatting arguments could have effects.
    fn taken(&self, expr: &Expr<'tcx>) -> Option<String> {
        let tcx = self.tcx;
        let E::Match(take, [some, none], hir::MatchSource::Normal) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, cell, [], _) = take.kind else {
            return None;
        };
        self.method(take, "take", None)?;
        if self.check.expr_ty(expr) != self.payload {
            return None;
        }
        let value = some_binding(tcx, self.check, some.pat)?;
        let PatKind::Expr(pat) = none.pat.kind else {
            return None;
        };
        let hir::PatExprKind::Path(ref path) = pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, pat.hir_id) else {
            return None;
        };
        if !tcx.is_lang_item(tcx.parent(ctor), LangItem::OptionNone)
            || some.guard.is_some()
            || none.guard.is_some()
            || !self.is(some.body, value)
            || !tcx.is_diagnostic_item(sym::Cell, self.check.expr_ty(cell).ty_adt_def()?.did())
        {
            return None;
        }
        let E::Block(block, None) = none.body.kind else {
            return None;
        };
        let ([stmt], None) = (block.stmts, block.expr) else {
            return None;
        };
        let St::Semi(panic) = stmt.kind else {
            return None;
        };
        let E::Call(fun, [arg]) = panic.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !matches!(fun.kind, E::Path(_)) || id.is_local() {
            return None;
        }
        // Rust 2018 passes the literal directly to begin_panic. Newer
        // editions first wrap it in format_arguments::from_str.
        let message = if tcx.is_lang_item(id, LangItem::PanicFmt) {
            let E::Call(format, [message]) = arg.kind else {
                return None;
            };
            let ty::FnDef(make, _) = *self.check.expr_ty(format).kind() else {
                return None;
            };
            if !matches!(format.kind, E::Path(_))
                || !tcx.is_lang_item(
                    self.check.expr_ty(arg).ty_adt_def()?.did(),
                    LangItem::FormatArguments,
                )
                || tcx.item_name(make).as_str() != "from_str"
                || make.is_local()
            {
                return None;
            }
            message
        } else if tcx.def_path_str(id) == "std::rt::begin_panic" {
            arg
        } else {
            return None;
        };
        if !matches!(message.kind, E::Lit(lit) if matches!(lit.node, rustc_ast::LitKind::Str(..))) {
            return None;
        }
        self.field(cell)
    }

    fn emit(&self, call: &Expr<'tcx>, cb: HirId, item: HirId, custom: bool) -> Option<()> {
        let E::Call(func, [arg, writer]) = call.kind else {
            return None;
        };
        if !self.is(func, cb) || self.check.expr_ty(call) != self.result {
            return None;
        }
        if !custom {
            let E::AddrOf(hir::BorrowKind::Ref, Mutability::Not, v) = arg.kind else {
                return None;
            };
            return (self.is(v, item)
                && self.is(writer, self.sink)
                && builtin_reborrow(self.check.expr_adjustments(arg))
                && matches!(self.check.expr_ty(func).kind(), ty::FnPtr(..)))
            .then_some(());
        }
        // The extra closure must forward its argument to Display on the
        // live formatter, without capturing or evaluating anything else.
        let E::AddrOf(hir::BorrowKind::Ref, Mutability::Mut, adapter) = writer.kind else {
            return None;
        };
        let E::Closure(closure) = adapter.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let E::MethodCall(_, value, [f], _) = body.value.kind else {
            return None;
        };
        let fmt = self.check.type_dependent_def_id(body.value.hir_id)?;
        let tr = self.tcx.trait_of_assoc(fmt)?;
        if !self.is(arg, item)
            || !self.is(value, local(param.pat, BindingMode::NONE)?)
            || !self.is(f, self.sink)
            || !matches!(self.check.expr_ty(func).kind(), ty::Param(_))
            || crate::types::dynamic(self.check.expr_ty(value).peel_refs()) != Some(tr)
            || !matches!(
                self.tcx.def_path_str(tr).as_str(),
                "core::fmt::Display" | "std::fmt::Display"
            )
        {
            return None;
        }
        self.method(body.value, "fmt", Some(tr))
    }

    fn separator(&self, stmt: &hir::Stmt<'tcx>) -> Option<String> {
        let St::Expr(expr) = stmt.kind else {
            return None;
        };
        let E::If(test, yes, None) = expr.kind else {
            return None;
        };
        let E::Unary(hir::UnOp::Not, empty) = strip_trivial_hir(test).kind else {
            return None;
        };
        let E::MethodCall(_, sep, [], _) = empty.kind else {
            return None;
        };
        let E::Block(block, None) = yes.kind else {
            return None;
        };
        let ([write], None) = (block.stmts, block.expr) else {
            return None;
        };
        let write = action(write)?;
        let E::MethodCall(_, sink, [text], _) = write.kind else {
            return None;
        };
        self.method(empty, "is_empty", None)?;
        self.method(write, "write_str", None)?;
        if !self.is(sink, self.sink)
            || self.check.expr_ty(write) != self.result
            || !crate::types::shared_str(self.check.expr_ty(sep))
            || self.field(text)? != self.field(sep)?
        {
            return None;
        }
        self.field(sep)
    }

    fn loop_body(&self, body: &'tcx hir::Body<'tcx>, custom: bool) -> Option<Plan> {
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let [start, branch] = block.stmts else {
            return None;
        };
        let St::Let(binding) = start.kind else {
            return None;
        };
        let cell = self.taken(binding.init?)?;
        let (iter, cb) = if custom {
            let PatKind::Tuple([a, b], _) = binding.pat.kind else {
                return None;
            };
            (local(a, BindingMode::MUT)?, local(b, BindingMode::MUT)?)
        } else {
            (
                local(binding.pat, BindingMode::MUT)?,
                local(body.params.get(2)?.pat, BindingMode::NONE)?,
            )
        };
        let St::Expr(test) = branch.kind else {
            return None;
        };
        let E::If(guard, yes, None) = test.kind else {
            return None;
        };
        let E::Let(first) = strip_trivial_hir(guard).kind else {
            return None;
        };
        let E::MethodCall(_, cursor, [], _) = first.init.kind else {
            return None;
        };
        let tr = self.tcx.lang_items().iterator_trait()?;
        self.method(first.init, "next", Some(tr))?;
        let item = some_binding(self.tcx, self.check, first.pat)?;
        let E::Block(yes, None) = yes.kind else {
            return None;
        };
        let ([emit, rest], None) = (yes.stmts, yes.expr) else {
            return None;
        };
        self.emit(action(emit)?, cb, item, custom)?;
        let rest = action(rest)?;
        let E::MethodCall(_, tail, [callback], _) = rest.kind else {
            return None;
        };
        self.method(rest, "try_for_each", Some(tr))?;
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let each = self.tcx.hir_body(closure.body);
        let [param] = each.params else { return None };
        let E::Block(step, None) = each.value.kind else {
            return None;
        };
        let [sep] = step.stmts else { return None };
        let separator = self.separator(sep)?;
        self.emit(step.expr?, cb, local(param.pat, BindingMode::NONE)?, custom)?;
        let E::Call(ok, [unit]) = block.expr?.kind else {
            return None;
        };
        let E::Path(ref path) = ok.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, ok.hir_id) else {
            return None;
        };
        if binding.els.is_some()
            || !self.is(cursor, iter)
            || !self.is(tail, iter)
            || !matches!(self.check.expr_ty(cursor).kind(), ty::Param(_))
            || self.check.expr_ty(rest) != self.result
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(ctor), LangItem::ResultOk)
            || !matches!(unit.kind, E::Tup([]))
        {
            return None;
        }
        Some(Plan::Loop {
            cell,
            separator,
            custom,
        })
    }

    fn forward(&self, id: DefId, tail: &Expr<'tcx>, custom: bool) -> Option<Plan> {
        let tcx = self.tcx;
        let target = if custom {
            let E::Call(fun, [owner, sink]) = tail.kind else {
                return None;
            };
            if !self.is(owner, self.owner)
                || !self.is(sink, self.sink)
                || !matches!(fun.kind, E::Path(_))
            {
                return None;
            }
            let ty::FnDef(method, args) = *self.check.expr_ty(fun).kind() else {
                return None;
            };
            ty::Instance::try_resolve(
                tcx,
                ty::TypingEnv::post_analysis(tcx, id),
                method,
                args.skip_binder(),
            )
            .ok()??
            .def_id()
        } else {
            let E::MethodCall(_, owner, [sink, callback], _) = tail.kind else {
                return None;
            };
            let ty::FnDef(method, _) = *self.check.expr_ty(callback).kind() else {
                return None;
            };
            let tr = tcx.trait_of_assoc(method)?;
            if !self.is(owner, self.owner)
                || !self.is(sink, self.sink)
                || !matches!(callback.kind, E::Path(_))
                || tr.is_local()
                || tcx.opt_associated_item(id)?.trait_item_def_id()? != method
                || tcx.item_name(method).as_str() != "fmt"
                || !matches!(tcx.crate_name(tr.krate).as_str(), "core" | "std")
            {
                return None;
            }
            let target = self.check.type_dependent_def_id(tail.hir_id)?;
            let style = format!("BaFmt{}", tcx.item_name(tr));
            return target.is_local().then_some(Plan::Forward {
                target,
                style: Some(style),
            });
        };
        target.is_local().then_some(Plan::Forward {
            target,
            style: None,
        })
    }
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    f: &mut Function<'tcx>,
) -> Option<Plan> {
    let tcx = types.tcx;
    if !key.is_original()
        || sig.safety().is_unsafe()
        || track_caller(tcx, key.id)
        || !(1..=3).contains(&sig.inputs().len())
        || sig.inputs().len() != body.params.len()
    {
        return None;
    }
    if sig.inputs().len() == 1 {
        return guard::Guard::prove(types, key, sig, f).map(Plan::Guard);
    }
    let ty::Ref(_, owner, Mutability::Not) = *sig.inputs()[0].kind() else {
        return None;
    };
    let ty::Ref(_, writer, Mutability::Mut) = *sig.inputs()[1].kind() else {
        return None;
    };
    let ty::Adt(def, args) = *owner.kind() else {
        return None;
    };
    let (ok, error) = result_parts(tcx, sig.output())?;
    if !ok.is_unit()
        || !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || def.repr().packed()
        || def.non_enum_variant().fields.len() != 2
        || !writer.is_adt()
        || !crate::types::fmt_sink(tcx, writer)
        || !matches!(
            tcx.def_path_str(error.ty_adt_def()?.did()).as_str(),
            "core::fmt::Error" | "std::fmt::Error"
        )
        || types.is_partial_view(owner)
    {
        return None;
    }
    let params: Vec<_> = args.types().collect();
    let custom = params.len() == 2;
    if !(1..=2).contains(&params.len())
        || args.consts().next().is_some()
        || !params.iter().all(|p| matches!(p.kind(), ty::Param(_)))
        || params
            != ty::GenericArgs::identity_for_item(tcx, key.id)
                .types()
                .collect::<Vec<_>>()
    {
        return None;
    }
    let scan = Scan {
        tcx,
        check: tcx.typeck_body(body.id()),
        result: sig.output(),
        payload: if custom {
            Ty::new_tup(tcx, &params)
        } else {
            params[0]
        },
        owner: local(body.params[0].pat, BindingMode::NONE)?,
        sink: local(body.params[1].pat, BindingMode::NONE)?,
    };
    let plan = if body.params.len() == 2
        && let Some(tail) = direct_tail(body.value)
    {
        scan.forward(key.id, tail, custom)?
    } else {
        if custom != (body.params.len() == 2) {
            return None;
        }
        scan.loop_body(body, custom)?
    };
    let name = types.name(def.did()).ok()?;
    let result = types.blood(sig.output()).ok()?;
    let mut declarations = types.witness_declarations.borrow_mut();
    let mut declare = |name: &str, args: &str, method: &str| {
        let code = format!("pub trait {name}{args} {{ fn {method} }}");
        (declarations
            .entry(name.into())
            .or_insert_with(|| code.clone())
            == &code)
            .then_some(())
    };
    declare("BaFmtCursor", "<T>", "next(mut this: Self) -> Option<T>")?;
    declare(
        "BaFmtWrite",
        "",
        &format!("write_str(mut this: Self, text: str) -> {result}"),
    )?;
    let mut writer = "S: std.Storable + BaFmtWrite".to_string();
    if let Plan::Forward {
        style: Some(style), ..
    } = &plan
    {
        declare(
            style,
            "<T>",
            &format!("emit(mut this: Self, move item: T) -> {result}"),
        )?;
        writer.push_str(&format!(" + {style}<T>"));
    }
    f.generics = vec![
        "T: std.Storable".into(),
        "I: BaFmtCursor<T> + std.Storable".into(),
        writer,
    ];
    let input = if custom {
        declare(
            "BaFmtWith",
            "<T, S>",
            &format!("invoke(mut this: Self, move item: T, mut sink: S) -> {result}"),
        )?;
        f.generics.push("F: BaFmtWith<T, S> + std.Storable".into());
        format!("{name}<I, F>")
    } else {
        format!("{name}<I>")
    };
    f.params = vec![("this".into(), input), ("sink".into(), "S".into())];
    if body.params.len() == 3 {
        f.params
            .push(("cb".into(), format!("(move T, mut S) -> {result}")));
    }
    f.output = result;
    f.effects.mutable.extend([0, 1]);
    f.erased_borrows = true;
    Some(plan)
}

impl Plan {
    pub(super) fn render<'tcx>(
        &self,
        program: &Program<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
    ) -> Code {
        match self {
            Plan::Guard(g) => g.render(program, lower),
            Plan::Forward { target, style } => {
                let key = Key::original(*target);
                let f = program.functions.get(&key).ok_or("missing formatter")?;
                let Some(Plan::Loop { custom, .. }) = &f.format_iter else {
                    return Err("unproven format loop".into());
                };
                if *custom != style.is_none() {
                    return Err("format callback shape".into());
                }
                let mut origins = vec![Some(0), Some(1)];
                let (args, cb) = if let Some(style) = style {
                    origins.push(None);
                    (
                        "T, I, S",
                        format!(
                            ", {{ (move item: T, mut out: S) -> {} => {style}.emit<S>(mut out, move item) }}",
                            f.output
                        ),
                    )
                } else {
                    ("T, I, S, F", String::new())
                };
                lower.calls.push(Call {
                    target: key,
                    handles_error: false,
                    origins,
                });
                Ok(format!("{{ {}<{args}>(mut this, mut sink{cb}) }}", f.name))
            }
            Plan::Loop {
                cell,
                separator,
                custom,
            } => {
                // BaFmtCursor provides Iterator::next with the default
                // try_for_each / try_fold contract. Poll before writing the
                // separator. On either error, never ask for another item.
                let (binding, call) = if *custom {
                    (
                        "(iter, cb)",
                        "BaFmtWith.invoke<F>(mut cb, move item, mut sink)",
                    )
                } else {
                    ("iter", "cb(move item, mut sink)")
                };
                Ok(format!(
                    r#"{{
    let saved = move this.{cell}
    this.{cell} = .None
    let {binding} = match move saved {{ .Some(v) => move v, .None => {{ assert false }} }}
    let first = true
    loop {{
        let item = match BaFmtCursor.next<I>(mut iter) {{ .Some(v) => move v, .None => break }}
        if !first && !this.{separator}.is_empty() {{
            match BaFmtWrite.write_str(mut sink, this.{separator}) {{
                .Ok(_) => {{}}, .Err(e) => {{ return .Err(e) }}
            }}
        }}
        first = false
        match {call} {{ .Ok(_) => {{}}, .Err(e) => {{ return .Err(e) }} }}
    }}
    .Ok(())
}}"#
                ))
            }
        }
    }
}
