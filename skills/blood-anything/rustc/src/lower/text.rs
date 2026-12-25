use super::*;
use crate::helpers::char_predicate;
use calls::{ascii_predicate, ascii_ranges};

// The suffix scan and eager split may visit additional scalars, in a different
// order. Keep the accepted language total, including short-circuited operands.
// In particular, checking only the return type or the Fn bound is insufficient.
fn pure_test<'tcx>(tcx: TyCtxt<'tcx>, check: &TypeckResults<'tcx>, e: &Expr<'tcx>) -> bool {
    let pure = |x| pure_test(tcx, check, x);
    let ty = check.expr_ty(e);
    if !ty.is_char() && !ty.is_bool() {
        return false;
    }
    match e.kind {
        E::Lit(_) | E::Path(_) => true,
        E::DropTemps(x) | E::Use(x, _) => pure(x),
        E::Block(body, _) => body.stmts.is_empty() && body.expr.is_some_and(pure),
        E::Unary(UnOp::Not, x) => pure(x),
        E::If(cond, yes, Some(no)) => pure(cond) && pure(yes) && pure(no),
        E::Binary(op, x, y) => {
            matches!(
                op.node,
                hir::BinOpKind::Eq
                    | hir::BinOpKind::Ne
                    | hir::BinOpKind::Lt
                    | hir::BinOpKind::Le
                    | hir::BinOpKind::Gt
                    | hir::BinOpKind::Ge
                    | hir::BinOpKind::And
                    | hir::BinOpKind::Or
            ) && pure(x)
                && pure(y)
        }
        E::Match(x, arms, MatchSource::Normal) => {
            pure(x) && arms.iter().all(|arm| arm.guard.is_none() && pure(arm.body))
        }
        E::MethodCall(_, x, [], _) if check.expr_ty(x).is_char() && pure(x) => {
            check.type_dependent_def_id(e.hir_id).is_some_and(|id| {
                let name = tcx.item_name(id);
                !id.is_local()
                    && tcx.crate_name(id.krate).as_str() == "core"
                    && tcx.trait_of_assoc(id).is_none()
                    && (ascii_predicate(name.as_str()).is_some()
                        || char_predicate(name.as_str()).is_some())
            })
        }
        _ => false,
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn scalar_test(&mut self, pat: &'tcx Expr<'tcx>, c: &str, setup: &mut Vec<String>) -> Code {
        let ty = self.check.expr_ty(pat);
        let name = self.unique_local(format!("baPattern{}", pat.hir_id.local_id.as_u32()));
        if ty.is_char() {
            setup.push(format!("let {name}: u32 = {}", self.expr(pat)?));
            return Ok(format!("{c} == {name}"));
        }
        if matches!(ty.peel_refs().kind(), ty::Array(element, _) | ty::Slice(element) if element.is_char())
        {
            self.helper("baCharIn");
            // Give the literal in &['a', 'b'][..] a fixed array slot. Blood
            // cannot infer the element type through a slice expression.
            let set = if let E::AddrOf(_, _, index) = pat.kind
                && let E::Index(array, range, _) = index.kind
                && matches!(array.kind, E::Array(_))
                && self.range_full(range)
            {
                array
            } else {
                pat
            };
            setup.push(format!(
                "let {name}: {} = {}",
                self.ty(self.check.expr_ty(set))?,
                self.expr(set)?
            ));
            return Ok(format!("baCharIn({name}, {c})"));
        }

        let pat = match pat.kind {
            E::Path(ref path)
                if let Res::Local(key) = self.check.qpath_res(path, pat.hir_id)
                    && let Some(&init) = self.local_closures.get(&key) =>
            {
                init
            }
            _ => pat,
        };
        let tcx = self.tcx;
        match pat.kind {
            E::Closure(closure)
                if pure_test(tcx, &self.check, tcx.hir_body(closure.body).value) =>
            {
                self.closure(pat, &[c], setup)
            }
            E::Path(_) if let ty::FnDef(id, _) = *ty.kind() => {
                if let Some(local) = id.as_local()
                    && tcx.is_mir_available(id)
                    && pure_test(tcx, tcx.typeck(local), tcx.hir_body_owned_by(local).value)
                {
                    return self.closure(pat, &[c], setup);
                }
                if !id.is_local()
                    && tcx.crate_name(id.krate).as_str() == "core"
                    && tcx.trait_of_assoc(id).is_none()
                    && tcx.impl_of_assoc(id).is_some_and(|imp| {
                        tcx.type_of(imp)
                            .instantiate_identity()
                            .skip_normalization()
                            .is_char()
                    })
                    && let Some((helper, _)) = char_predicate(tcx.item_name(id).as_str())
                {
                    self.helper(helper);
                    return Ok(format!("{helper}({c})"));
                }
                Err("unsupported character predicate".into())
            }
            _ => Err("unsupported character pattern or impure predicate".into()),
        }
    }

    // Capture the receiver before evaluating a count, delimiter or move
    // capture. A pattern expression must run exactly once, even for "".
    fn pattern_call(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        pat: Option<&'tcx Expr<'tcx>>,
        helper: &'static str,
        options: &str,
        mut setup: Vec<String>,
    ) -> Code {
        let n = receiver.hir_id.local_id.as_u32();
        let c = self.unique_local(format!("baScalar{n}"));
        let text = self.expr(receiver)?;
        let test = match pat {
            Some(pat) => self.scalar_test(pat, &c, &mut setup)?,
            None => ascii_ranges(&c, u8::is_ascii_whitespace),
        };
        self.helper(helper);
        let call =
            |text: &str| format!("{helper}({text}, {options}, {{ ({c}: u32) -> bool => {test} }})");
        if setup.is_empty() {
            return Ok(call(&text));
        }
        let input = self.unique_local(format!("baInput{n}"));
        setup.insert(0, format!("let {input}: str = ({text}).clone()"));
        setup.push(call(&input));
        Ok(block(&setup))
    }

    pub(super) fn text_matches(
        &mut self,
        method: &str,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let options = match method {
            "trim" | "trim_start" | "trim_end" => {
                self.helper("baTrim");
                let text = self.expr(receiver)?;
                if method == "trim" {
                    return Ok(Some(format!("baTrim({text})")));
                }
                let copy =
                    self.unique_local(format!("baTrimmed{}", receiver.hir_id.local_id.as_u32()));
                let range = if method == "trim_start" {
                    format!("baTrimStart({copy})..")
                } else {
                    format!("0..baTrimEnd({copy})")
                };
                return Ok(Some(block(&[
                    format!("let {copy}: str = ({text}).clone()"),
                    format!("({copy}[{range}]).clone()"),
                ])));
            }
            "trim_matches" | "trim_ascii" => "true, true",
            "trim_start_matches" | "trim_ascii_start" => "true, false",
            "trim_end_matches" | "trim_ascii_end" => "false, true",
            "split_once" | "rsplit_once" if let [pat] = args => {
                if method == "split_once"
                    && let Some(by) = self.text_pattern(pat)?
                {
                    self.helper("baSplitOnce");
                    return Ok(Some(format!("baSplitOnce({}, {by})", self.expr(receiver)?)));
                }
                let last = if method == "rsplit_once" {
                    "true"
                } else {
                    "false"
                };
                return self
                    .pattern_call(receiver, Some(pat), "baSplitOnceBy", last, vec![])
                    .map(Some);
            }
            _ => return Ok(None),
        };
        if let [pat] = args
            && self.check.expr_ty(pat).peel_refs().is_str()
        {
            self.helper("baTrimText");
            let left = method == "trim_start_matches";
            return Ok(Some(format!(
                "baTrimText(({}).clone(), {}, {left})",
                self.expr(receiver)?,
                self.expr(pat)?
            )));
        }
        self.pattern_call(receiver, args.first(), "baTrimBy", options, vec![])
            .map(Some)
    }

    // Only a fresh, directly consumed split can be materialized here. An
    // iterator stored in a variable has observable cursor state.
    pub(super) fn split_terminal(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        iter: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let (source, receiver, split_args) = match iter.kind {
            E::MethodCall(_, receiver, args, _)
                if let Some(id) = self.check.type_dependent_def_id(iter.hir_id) =>
            {
                (id, receiver, args)
            }
            E::Call(fun, [receiver, args @ ..])
                if matches!(fun.kind, E::Path(_))
                    && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() =>
            {
                (id, receiver, args)
            }
            _ => return Ok(None),
        };
        if !self.check.expr_ty_adjusted(receiver).peel_refs().is_str()
            || tcx.crate_name(source.krate).as_str() != "core"
            || tcx.trait_of_assoc(source).is_some()
            || !tcx.trait_of_assoc(id).is_some_and(|tr| {
                tcx.is_lang_item(tr, crate::LangItem::Iterator)
                    || (tcx.crate_name(tr.krate).as_str() == "core"
                        && tcx.item_name(tr).as_str() == "DoubleEndedIterator")
            })
        {
            return Ok(None);
        }
        let op = tcx.item_name(id);
        let op = op.as_str();
        match op {
            "count" | "next" | "next_back" | "last" | "nth" | "nth_back" => (),
            "collect"
                if let ty::Adt(def, params) = self.check.expr_ty(e).kind()
                    && tcx.is_diagnostic_item(sym::Vec, def.did())
                    && crate::types::shared_str(params.type_at(0)) =>
            {
                ()
            }
            _ => return Ok(None),
        }
        let n = e.hir_id.local_id.as_u32();
        let method = tcx.item_name(source);
        let Some(pieces) = self.split_parts(receiver, method.as_str(), split_args)? else {
            return Ok(None);
        };
        if op == "collect" {
            return Ok(Some(pieces));
        }
        let parts = self.unique_local(format!("baPieces{n}"));
        let mut lines = vec![format!("let {parts}: Vec<str> = {pieces}")];
        if op == "count" {
            lines.push(format!("{parts}.len()"));
        } else {
            let at = self.unique_local(format!("baNth{n}"));
            let index = match args {
                [index] => self.expr(index)?,
                _ => "0".to_owned(),
            };
            lines.push(format!("let {at}: u64 = {index}"));
            let index = if matches!(op, "next_back" | "last" | "nth_back") {
                format!("{parts}.len() - 1 - {at}")
            } else {
                at.clone()
            };
            lines.push(format!("if {at} < {parts}.len() {{ Option<str>.Some({parts}[{index}].clone()) }} else {{ Option<str>.None }}"));
        }
        Ok(Some(block(&lines)))
    }

    fn split_parts(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        method: &str,
        split_args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let n = receiver.hir_id.local_id.as_u32();
        let mut setup = Vec::new();
        let (limit, pat) = match (method, split_args) {
            ("split_whitespace", []) => {
                self.helper("baSplitWhitespace");
                return Ok(Some(format!("baSplitWhitespace({})", self.expr(receiver)?)));
            }
            (
                "split" | "rsplit" | "split_inclusive" | "split_terminator" | "rsplit_terminator",
                [pat],
            ) => ("18446744073709551615u64".to_owned(), Some(pat)),
            ("splitn" | "rsplitn", [count, pat]) => {
                let limit = self.unique_local(format!("baLimit{n}"));
                setup.push(format!("let {limit}: u64 = {}", self.expr(count)?));
                (limit, Some(pat))
            }
            ("split_ascii_whitespace", []) => ("18446744073709551615u64".to_owned(), None),
            _ => return Ok(None),
        };
        if pat.is_some_and(|p| self.check.expr_ty(p).peel_refs().is_str()) {
            return Ok(None);
        }
        let reverse = method.starts_with('r');
        let inclusive = method == "split_inclusive";
        let words = method == "split_ascii_whitespace";
        let terminator = inclusive || words || method.ends_with("_terminator");
        let options = format!("{limit}, {reverse}, {inclusive}, {terminator}, {words}");
        self.pattern_call(receiver, pat, "baSplitBy", &options, setup)
            .map(Some)
    }
}
