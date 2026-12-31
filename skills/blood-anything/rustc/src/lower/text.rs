use super::*;
use crate::helpers::char_predicate;
use calls::{ascii_predicate, ascii_ranges};

pub(super) enum CharCursor {
    Chars { text: String, index: String },
    CharIndices { text: String, index: String },
    Utf16 { units: String, index: String },
    Bytes { text: String, index: String },
    Case { scalars: String, index: String },
    Split { parts: String, index: String },
}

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
    pub(super) fn shared_text_vec(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(def, params)
            if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                && crate::types::shared_str(params.type_at(0)))
    }

    pub(super) fn owned_text_local(&self, expr: &Expr<'tcx>) -> bool {
        self.expr_local(expr).is_some_and(|key| {
            !self.origins.contains_key(&key)
                && self.check.expr_ty(expr).ty_adt_def()
                    .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        })
    }

    // In stdin().read_line(&mut buffer).expect(literal), the error is
    // observable only as a panic. A provider returns Some(line), including
    // the newline when present, Some("") at EOF, and None on an I/O or
    // decoding failure. Append once and return the number of bytes read.
    pub(super) fn stdin_expect(
        &mut self,
        call: &Expr<'tcx>,
        read: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, input, [arg], _) = read.kind else { return Ok(None) };
        let E::Call(fun, []) = input.kind else { return Ok(None) };
        let ty::FnDef(stdin, _) = *self.check.expr_ty(fun).kind() else { return Ok(None) };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = arg.kind else {
            return Ok(None);
        };
        let Some(expect) = self.check.type_dependent_def_id(call.hir_id) else { return Ok(None) };
        if !matches!(fun.kind, E::Path(_))
            || stdin.is_local()
            || self.tcx.crate_name(stdin.krate).as_str() != "std"
            || self.tcx.def_path_str(stdin) != "std::io::stdin"
            || !self.inherent_std_call(read, "read_line")
            || self.tcx.crate_name(expect.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(expect).is_some()
            || self.tcx.item_name(expect).as_str() != "expect"
            || result_parts(self.tcx, self.check.expr_ty(read)).is_none()
            || !self.owned_text_local(place)
            || !self.check.expr_adjustments(place).is_empty()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(arg))
        {
            return Ok(None);
        }
        let buffer = self.expr(place)?;
        let line = self.unique_local("baInputLine".into());
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaStdin".into(),
            "pub service BaStdin {\n    fn read_line() -> Option<str>;\n}".into(),
        );
        self.effects.needs.insert("BaStdin".into());
        Ok(Some(format!(
            "match BaStdin.read_line() {{ .None => {{ assert false }}, .Some({line}) => {{ {buffer}.push({line})\n{line}.len() }} }}"
        )))
    }

    pub(super) fn str_method(&self, id: DefId, name: &str) -> bool {
        self.tcx.item_name(id).as_str() == name && self.inherent_str_method(id)
    }

    fn inherent_str_method(&self, id: DefId) -> bool {
        let tcx = self.tcx;
        tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_str())
    }

    pub(super) fn is_text_call(&self, expr: &Expr<'tcx>, methods: &[&str]) -> bool {
        let id = match expr.kind {
            E::MethodCall(..) => self.check.type_dependent_def_id(expr.hir_id),
            E::Call(fun, _) if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() => Some(id),
            _ => None,
        };
        id.is_some_and(|id| {
            self.tcx.def_kind(id) == hir::def::DefKind::AssocFn
                && methods.iter().any(|name| self.str_method(id, name))
        })
    }

    pub(super) fn inherent_char_method(&self, id: DefId) -> bool {
        let tcx = self.tcx;
        tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_char())
    }

    pub(super) fn text_iterator(
        &mut self,
        mode: hir::BindingMode,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let tcx = self.tcx;
        let E::MethodCall(_, receiver, args, _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        // Char and &str patterns have no callbacks. Evaluate both operands here, even
        // if collect follows other reads or assignments to those operands.
        if mode == hir::BindingMode::NONE
            && let [pat] = args
            && (self.check.expr_ty(pat).is_char()
                || crate::types::shared_str(self.check.expr_ty(pat)))
            && self.str_method(id, "split")
            && let Some(value) = self.split_parts(receiver, "split", args)?
        {
            lines.push(format!("let {}: Vec<str> = {value}", self.local_name(key)));
            self.text_splits.insert(key);
            return Ok(true);
        }
        let method = tcx.item_name(id);
        if mode == hir::BindingMode::MUT
            && matches!((method.as_str(), args), ("split", [_]) | ("split_whitespace", []))
            && self.inherent_str_method(id)
            && let Some(value) = self.split_parts(receiver, method.as_str(), args)?
        {
            // A split cursor is lazy but total over immutable text for the
            // pure patterns accepted by split_parts. Materializing the fields
            // once and advancing an independent cursor is therefore exact.
            let parts = self.local_name(key);
            let index = self.unique_local(format!("baSplitCursor{}", key.local_id.as_u32()));
            lines.push(format!("let {parts}: Vec<str> = {value}"));
            lines.push(format!("let {index}: u64 = 0"));
            self.char_cursors
                .insert(key, CharCursor::Split { parts, index });
            return Ok(true);
        }
        if mode != hir::BindingMode::MUT || !args.is_empty() {
            return Ok(false);
        }
        let n = key.local_id.as_u32();
        let name = tcx.item_name(id);
        if matches!(name.as_str(), "to_uppercase" | "to_lowercase")
            && self.inherent_char_method(id)
            && self.check.expr_ty(receiver).peel_refs().is_char()
        {
            let input = self.expr(receiver)?;
            let scalars = self.unique_local(format!("baScalars{n}"));
            let index = self.unique_local(format!("baCursor{n}"));
            let upper = name.as_str() == "to_uppercase";
            lines.push(format!(
                "let {scalars}: [u32; 3] = baCaseMapping({input}, {upper})"
            ));
            lines.push(format!("let {index}: u64 = 0"));
            self.char_cursors
                .insert(key, CharCursor::Case { scalars, index });
            return Ok(true);
        }
        if self.str_method(id, "encode_utf16") || self.str_method(id, "bytes") {
            let ty = self.check.expr_ty(receiver).peel_refs();
            if !ty.is_str()
                && !ty
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
            {
                return Ok(false);
            }
            if self.str_method(id, "bytes") {
                let input = self.expr(receiver)?;
                let text = self.unique_local(format!("baCursorText{n}"));
                let index = self.unique_local(format!("baCursor{n}"));
                lines.push(format!("let {text}: str = ({input})[0..].clone()"));
                lines.push(format!("let {index}: u64 = 0"));
                self.char_cursors
                    .insert(key, CharCursor::Bytes { text, index });
                return Ok(true);
            }
            // Snapshot the units once. Each next() advances by one code unit,
            // including when only the first half of a surrogate pair was read.
            let input = self.expr(receiver)?;
            let units = self.unique_local(format!("baUnits{n}"));
            let index = self.unique_local(format!("baCursor{n}"));
            self.helper("baUtf16");
            lines.push(format!("let {units}: Vec<u16> = baUtf16({input})"));
            lines.push(format!("let {index}: u64 = 0"));
            self.char_cursors
                .insert(key, CharCursor::Utf16 { units, index });
            return Ok(true);
        }
        if self.str_method(id, "chars") && self.scalar_reads_only(key) {
            let input = self.expr(receiver)?;
            let text = self.unique_local(format!("baCursorText{n}"));
            let index = self.unique_local(format!("baCursor{n}"));
            lines.push(format!("let {text}: str = ({input})[0..].clone()"));
            lines.push(format!("let {index}: u64 = 0"));
            self.char_cursors
                .insert(key, CharCursor::Chars { text, index });
            return Ok(true);
        }
        if name.as_str() != "peekable"
            || !tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, crate::LangItem::Iterator))
        {
            return Ok(false);
        }
        let E::MethodCall(_, text, [], _) = receiver.kind else {
            return Ok(false);
        };
        let Some(method) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(false);
        };
        let chars = self.str_method(method, "chars");
        if !chars && !self.str_method(method, "char_indices") {
            return Ok(false);
        }
        // Rebinding the input must not affect an existing cursor.
        let input = self.expr(text)?;
        let text = self.unique_local(format!("baCursorText{n}"));
        let index = self.unique_local(format!("baCursor{n}"));
        // A whole-range slice copies as str even when the input is view str.
        lines.push(format!("let {text}: str = ({input})[0..].clone()"));
        lines.push(format!("let {index}: u64 = 0"));
        let cursor = if chars {
            CharCursor::Chars { text, index }
        } else {
            CharCursor::CharIndices { text, index }
        };
        self.char_cursors.insert(key, cursor);
        Ok(true)
    }

    // Every use of a `chars()` local steps it, steps a fresh clone, or reads
    // the remaining text, so a byte offset into the text is the whole state.
    // A cursor that only steps already has its own representation.
    fn scalar_reads_only(&self, key: hir::HirId) -> bool {
        struct Uses<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            exact: bool,
            steps_only: bool,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for Uses<'_, '_, 'tcx> {
            type NestedFilter = rustc_middle::hir::nested_filter::OnlyBodies;
            fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
                self.lower.tcx
            }
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if let E::Path(hir::QPath::Resolved(None, path)) = expr.kind
                    && path.res == Res::Local(self.key)
                {
                    let step = self.lower.scalar_read(expr);
                    self.exact &= step.is_some();
                    self.steps_only &= step == Some(true);
                }
                hir::intravisit::walk_expr(self, expr);
            }
        }
        let mut uses = Uses { lower: self, key, exact: true, steps_only: true };
        let body = self.tcx.hir_body_owned_by(self.tcx.hir_enclosing_body_owner(key));
        hir::intravisit::Visitor::visit_expr(&mut uses, body.value);
        uses.exact && !uses.steps_only
    }

    // Some(true) for a plain step.
    fn scalar_read(&self, expr: &Expr<'tcx>) -> Option<bool> {
        let tcx = self.tcx;
        let hir::Node::Expr(call) = tcx.parent_hir_node(expr.hir_id) else {
            return None;
        };
        let E::MethodCall(_, receiver, [], _) = call.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(call.hir_id)?;
        if receiver.hir_id != expr.hir_id {
            return None;
        }
        let next = |id: DefId| {
            tcx.item_name(id).as_str() == "next"
                && tcx.trait_of_assoc(id)
                    .is_some_and(|tr| tcx.is_lang_item(tr, crate::LangItem::Iterator))
        };
        match tcx.trait_of_assoc(id) {
            None => (tcx.crate_name(id.krate).as_str() == "core" && tcx.item_name(id).as_str() == "as_str").then_some(false),
            Some(tr) if tcx.is_lang_item(tr, crate::LangItem::Clone) => {
                matches!(tcx.parent_hir_node(call.hir_id), hir::Node::Expr(outer)
                    if matches!(outer.kind, E::MethodCall(_, inner, [], _) if inner.hir_id == call.hir_id)
                        && self.check.type_dependent_def_id(outer.hir_id).is_some_and(next))
                .then_some(false)
            }
            Some(_) => next(id).then_some(true),
        }
    }

    pub(super) fn char_cursor_read(
        &self,
        receiver: &Expr<'tcx>,
        id: DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        // Reading a fresh clone leaves the original cursor where it is.
        let (receiver, cloned) = match receiver.kind {
            E::MethodCall(_, inner, [], _)
                if self.check.expr_ty(inner) == self.check.expr_ty(receiver)
                    && self.check.type_dependent_def_id(receiver.hir_id)
                        .and_then(|method| self.tcx.trait_of_assoc(method))
                        .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Clone)) =>
            {
                (inner, true)
            }
            _ => (receiver, false),
        };
        let E::Path(ref path) = receiver.kind else {
            return Ok(None);
        };
        let Res::Local(key) = self.check.qpath_res(path, receiver.hir_id) else {
            return Ok(None);
        };
        let Some(cursor) = self.char_cursors.get(&key) else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let next = name == "next"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, crate::LangItem::Iterator));
        if cloned && !(next && matches!(cursor, CharCursor::Chars { .. } | CharCursor::CharIndices { .. })) {
            return Ok(None);
        }
        match cursor {
            CharCursor::Chars { text, index }
                if name == "as_str"
                    && tcx.crate_name(id.krate).as_str() == "core"
                    && tcx.trait_of_assoc(id).is_none() =>
            {
                Ok(Some(format!("{text}[{index}..].clone()")))
            }
            CharCursor::Case { scalars, index } if next => {
                self.helper("baReadCase");
                Ok(Some(format!("baReadCase({scalars}, mut {index})")))
            }
            CharCursor::Bytes { text, index } if next => {
                self.helper("baReadByte");
                Ok(Some(format!("baReadByte({text}, mut {index})")))
            }
            CharCursor::Bytes { .. } => Err("unsupported byte cursor operation".into()),
            CharCursor::Utf16 { units, index } if next => {
                self.helper("baReadUtf16");
                Ok(Some(format!("baReadUtf16({units}, mut {index})")))
            }
            CharCursor::Split { parts, index } if next => Ok(Some(block(&[
                format!("if {index} >= {parts}.len() {{ Option<str>.None }} else {{"),
                format!("    let baSplitValue: str = {parts}[{index}].clone()"),
                format!("    {index} += 1"),
                "    Option<str>.Some(baSplitValue)".into(),
                "}".into(),
            ]))),
            CharCursor::Chars { text, index } | CharCursor::CharIndices { text, index }
                if next
                    || (name == "peek"
                        && tcx.crate_name(id.krate).as_str() == "core"
                        && tcx.trait_of_assoc(id).is_none()) =>
            {
                self.helper("baReadChar");
                let read = format!("baReadChar({text}, mut {index}, {})", next && !cloned);
                if matches!(cursor, CharCursor::CharIndices { .. }) {
                    return Ok(Some(read));
                }
                Ok(Some(format!(
                    "(match {read} {{ .Some(baChar) => Option<u32>.Some(baChar.1), .None => Option<u32>.None }})"
                )))
            }
            CharCursor::Chars { .. } => Err("unsupported char cursor operation".into()),
            CharCursor::Case { .. } => Err("unsupported case iterator operation".into()),
            CharCursor::Utf16 { .. } => Err("unsupported UTF-16 cursor operation".into()),
            CharCursor::Split { .. } => Err("unsupported split cursor operation".into()),
            CharCursor::CharIndices { .. } => {
                Err("unsupported peekable char indices operation".into())
            }
        }
    }

    // Blood cannot infer the element type through a slice of an array
    // literal. Pass the whole array directly for &['a', 'b'][..].
    fn char_set_expr(&self, pat: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
        if let E::AddrOf(_, _, index) = pat.kind
            && let E::Index(array, range, _) = index.kind
            && matches!(array.kind, E::Array(_))
            && self.range_full(range)
        {
            return array;
        }
        pat
    }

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
            let set = self.char_set_expr(pat);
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
        let options = if options.is_empty() {
            String::new()
        } else {
            format!("{options}, ")
        };
        let call =
            |text: &str| format!("{helper}({text}, {options}{{ ({c}: u32) -> bool => {test} }})");
        if setup.is_empty() {
            return Ok(call(&text));
        }
        let input = self.unique_local(format!("baInput{n}"));
        setup.insert(0, format!("let {input}: str = ({text})[0..].clone()"));
        setup.push(call(&input));
        Ok(block(&setup))
    }

    pub(super) fn ascii_sequence(
        &mut self,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !matches!(
            (tcx.item_name(id).as_str(), args),
            ("is_ascii", []) | ("eq_ignore_ascii_case", [_])
        ) || tcx.crate_name(id.krate).as_str() != "core"
            || tcx.trait_of_assoc(id).is_some()
        {
            return Ok(None);
        }
        let Some(imp) = tcx.impl_of_assoc(id) else {
            return Ok(None);
        };
        let text = match tcx.type_of(imp).skip_binder().kind() {
            ty::Str => true,
            ty::Slice(element) if *element == tcx.types.u8 => false,
            _ => return Ok(None),
        };
        // A custom Deref may run user code. Only use representations that
        // Blood can read directly as text or a byte slice.
        for operand in std::iter::once(receiver).chain(args) {
            let ty = self.check.expr_ty(operand).peel_refs();
            let supported = if text {
                ty.is_str()
                    || self.program.types.shared_text(ty)
                    || crate::types::cow_str(tcx, ty)
                    || ty
                        .ty_adt_def()
                        .is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::String))
            } else {
                matches!(ty.kind(), ty::Slice(t) | ty::Array(t, _) if *t == tcx.types.u8)
                    || matches!(ty.kind(), ty::Adt(def, params)
                        if tcx.is_diagnostic_item(sym::Vec, def.did()) && params.type_at(0) == tcx.types.u8)
            };
            if !supported {
                return Err("unsupported ASCII operand coercion".into());
            }
        }
        let left = self.expr(receiver)?;
        let [other] = args else {
            self.helper("baIsAscii");
            return Ok(Some(format!("baIsAscii({left})")));
        };
        let right = self.expr(other)?;
        let compare = |input: &str| {
            if text {
                format!("({input}).eq_ignore_ascii_case({right})")
            } else {
                self.helper("baEqAsciiBytes");
                format!("baEqAsciiBytes({input}, {right})")
            }
        };
        // Rust reads the left reference before the argument can rebind it.
        // Blood can otherwise observe the new binding at the call site.
        let mut scan = EffectScan::new(&self.check);
        intravisit::Visitor::visit_expr(&mut scan, other);
        if !scan.effects {
            return Ok(Some(compare(&left)));
        }
        let n = receiver.hir_id.local_id.as_u32();
        let saved = self.unique_local(format!("baAsciiInput{n}"));
        let copy = if text {
            format!("({left})[0..].clone()")
        } else {
            let bytes = self.unique_local(format!("baAsciiBytes{n}"));
            format!("{{ let {bytes}: [u8] = {left}; {bytes}.to_vec() }}")
        };
        Ok(Some(block(&[
            format!("let {saved} = {copy}"),
            compare(&saved),
        ])))
    }

    pub(super) fn replace_text(
        &mut self,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let (from, to, count) = match (tcx.item_name(id).as_str(), args) {
            ("replace", [from, to]) => (from, to, None),
            ("replacen", [from, to, count]) => (from, to, Some(count)),
            _ => return Ok(None),
        };
        if tcx.crate_name(id.krate).as_str() != "alloc"
            || tcx.trait_of_assoc(id).is_some()
            || !tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_str())
        {
            return Ok(None);
        }
        let mut input = self.expr(receiver)?;
        // Evaluating later arguments can reassign an earlier &str or &[char].
        let simple = |e: &Expr<'_>| matches!(e.kind, E::Lit(_) | E::Path(_));
        let save_to = count.is_some_and(|n| !simple(n));
        let save_pattern = !simple(to) || save_to;
        if !simple(from) || save_pattern {
            input = format!("({input})[0..].clone()");
        }
        let ty = self.check.expr_ty(from).peel_refs();
        let mut setup = Vec::new();
        let (helper, pattern) = if matches!(ty.kind(), ty::Array(c, _) | ty::Slice(c) if c.is_char())
        {
            let set = self.char_set_expr(from);
            let mut pattern = self.expr(set)?;
            if save_pattern {
                let saved = self.unique_local(format!("baSet{}", from.hir_id.local_id.as_u32()));
                let saved_input =
                    self.unique_local(format!("baText{}", receiver.hir_id.local_id.as_u32()));
                setup.push(format!("let {saved_input}: str = {input}"));
                setup.push(format!(
                    "let {saved}: {} = {pattern}",
                    self.ty(self.check.expr_ty(set))?
                ));
                input = saved_input;
                pattern = saved;
            }
            ("baReplaceChars", pattern)
        } else if ty.is_char() {
            (
                "baReplace",
                format!("std.text.from_scalar({})", self.expr(from)?),
            )
        } else if ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), crate::LangItem::String))
        {
            let mut pattern = self.expr(from)?;
            if save_pattern {
                pattern = format!("({pattern})[0..].clone()");
            }
            ("baReplace", pattern)
        } else {
            return Err("replace pattern".into());
        };
        self.helper(helper);
        let mut replacement = self.expr(to)?;
        if save_to {
            replacement = format!("({replacement})[0..].clone()");
        }
        let limit = match count {
            Some(n) => self.expr(n)?,
            None => "18446744073709551615u64".to_owned(),
        };
        let call = format!("{helper}({input}, {pattern}, {replacement}, {limit})");
        if setup.is_empty() {
            return Ok(Some(call));
        }
        setup.push(call);
        Ok(Some(block(&setup)))
    }

    fn text_before_pattern(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        pattern: &'tcx Expr<'tcx>,
    ) -> Code {
        let input = self.expr(receiver)?;
        // Evaluating the pattern can rebind a Rust &str. Blood would then
        // read the replacement through the first argument's view.
        let simple = |e: &Expr<'_>| matches!(e.kind, E::Lit(_) | E::Path(_));
        if simple(pattern) || matches!(pattern.kind, E::Array(items) if items.iter().all(simple)) {
            return Ok(input);
        }
        Ok(format!("({input})[0..].clone()"))
    }

    fn search_text(
        &mut self,
        method: &str,
        receiver: &'tcx Expr<'tcx>,
        pattern: &'tcx Expr<'tcx>,
    ) -> Code {
        let pat = self.check.expr_ty(pattern).peel_refs();
        let set = matches!(pat.kind(), ty::Array(c, _) | ty::Slice(c) if c.is_char());
        // scalar_test checks the predicate body for purity and totality.
        let predicate =
            matches!(pattern.kind, E::Closure(c) if self.tcx.closure_captures(c.def_id).is_empty())
                || matches!(pattern.kind, E::Path(_))
                    && matches!(pat.kind(), ty::FnDef(id, _) if !id.is_local());
        if set || predicate {
            match method {
                "starts_with" | "ends_with" => {
                    let last = if method == "ends_with" {
                        "true"
                    } else {
                        "false"
                    };
                    return self.pattern_call(receiver, Some(pattern), "baEdgeBy", last, vec![]);
                }
                "find" | "contains" => {
                    let found =
                        self.pattern_call(receiver, Some(pattern), "baFindBy", "", vec![])?;
                    return Ok(if method == "contains" {
                        format!("({found}).is_some()")
                    } else {
                        found
                    });
                }
                _ => {}
            }
        }
        let input = self.text_before_pattern(receiver, pattern)?;
        if set {
            let set = self.char_set_expr(pattern);
            let helper = match method {
                "matches" => "baCountMatchesChars",
                "rfind" => "baRfindChars",
                "strip_suffix" => "baStripSuffixChars",
                "strip_prefix" => "baStripPrefixChars",
                _ => return Err(format!("{method} pattern")),
            };
            self.helper(helper);
            return Ok(format!("{helper}({input}, {})", self.expr(set)?));
        }
        let by = if pat.is_char() {
            if let Some(text) = self.text_pattern(pattern)? {
                text
            } else {
                // Blood treats scalar conversion as fallible in a pattern guard.
                self.guard_effects += 1;
                format!("std.text.from_scalar({})", self.expr(pattern)?)
            }
        } else if pat.is_str()
            || pat
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))
        {
            self.expr(pattern)?
        } else {
            return Err(format!("{method} pattern"));
        };
        match method {
            "find" | "rfind" => Ok(format!("(try std.text.{method}({input}, {by})).ok()")),
            "contains" | "starts_with" | "ends_with" => Ok(format!("({input}).{method}({by})")),
            "matches" => {
                self.helper("baCountMatches");
                Ok(format!("baCountMatches({input}, {by})"))
            }
            "strip_suffix" => {
                self.helper("baStripSuffix");
                Ok(format!("baStripSuffix({input}, {by})"))
            }
            "strip_prefix" => {
                self.helper("baStripPrefix");
                Ok(format!("baStripPrefix({input}, {by})"))
            }
            _ => Err(format!("{method} pattern")),
        }
    }

    pub(super) fn text_matches(
        &mut self,
        method: &str,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let options = match method {
            "strip_suffix" | "strip_prefix" | "rfind" | "find" | "contains" | "starts_with"
            | "ends_with"
                if let [pattern] = args =>
            {
                return self.search_text(method, receiver, pattern).map(Some);
            }
            "trim" | "trim_start" | "trim_end" | "trim_left" | "trim_right" => {
                self.helper("baTrim");
                let text = self.expr(receiver)?;
                if method == "trim" {
                    return Ok(Some(format!("baTrim({text})")));
                }
                let copy =
                    self.unique_local(format!("baTrimmed{}", receiver.hir_id.local_id.as_u32()));
                let range = if matches!(method, "trim_start" | "trim_left") {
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
                    let input = self.text_before_pattern(receiver, pat)?;
                    return Ok(Some(format!("baSplitOnce({input}, {by})")));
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

    // Stored splits are only available to collect, which consumes the entire
    // iterator. All other operations require observable cursor state.
    pub(super) fn split_terminal(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        iter: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let op = tcx.item_name(id);
        let op = op.as_str();
        if !tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_lang_item(tr, crate::LangItem::Iterator)
                || (tcx.crate_name(tr.krate).as_str() == "core"
                    && tcx.item_name(tr).as_str() == "DoubleEndedIterator")
        }) {
            return Ok(None);
        }
        let iter = match op {
            "count" | "next" | "next_back" | "last" | "nth" | "nth_back" => iter,
            "collect" if self.shared_text_vec(self.check.expr_ty(e)) => {
                if let E::Path(ref path) = iter.kind
                    && let Res::Local(key) = self.check.qpath_res(path, iter.hir_id)
                    && self.text_splits.contains(&key)
                {
                    return Ok(Some(self.local_name(key)));
                }
                iter
            }
            "collect" if let Some(source) = self.text_copy_source(iter, self.check.expr_ty(e)) => {
                source
            }
            _ => return Ok(None),
        };
        // A collect terminal consumes every filtered split field exactly
        // once, in order. The split scan itself is pure and total for the
        // patterns accepted below, so materializing it before running the
        // filter callbacks does not reorder observable effects.
        let mut filter = None;
        let iter = if op == "collect"
            && let E::MethodCall(_, source, [predicate], _) = iter.kind
            && self.iterator_method(iter, "filter")
            && matches!(predicate.kind, E::Closure(_))
        {
            filter = Some(predicate);
            source
        } else {
            iter
        };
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
            || !self.inherent_str_method(source)
        {
            return Ok(None);
        }
        let n = e.hir_id.local_id.as_u32();
        let method = tcx.item_name(source);
        // Only fuse a fresh str::Matches with Iterator::count. A stored
        // iterator could have been partially consumed.
        if op == "count"
            && method.as_str() == "matches"
            && let [pattern] = split_args
        {
            return self.search_text("matches", receiver, pattern).map(Some);
        }
        let Some(pieces) = self.split_parts(receiver, method.as_str(), split_args)? else {
            return Ok(None);
        };
        if op == "collect" {
            let Some(predicate) = filter else {
                return Ok(Some(pieces));
            };
            let parts = self.unique_local(format!("baFilteredParts{n}"));
            let filtered = self.unique_local(format!("baFiltered{n}"));
            let item = self.unique_local(format!("baFilterItem{n}"));
            let mut lines = vec![format!("let {parts}: Vec<str> = {pieces}")];
            // The filter closure is constructed after the split receiver and
            // pattern. Capture setup must therefore see any Copy value already
            // updated by the separator expression.
            let keep = self.closure(predicate, &[&item], &mut lines)?;
            lines.push(format!("let {filtered}: Vec<str> = []"));
            lines.push(format!("for {item} in move {parts} {{"));
            lines.push(format!("    if !({keep}) {{ continue }}"));
            lines.push(format!("    {filtered}.push(move {item})"));
            lines.push("}".into());
            lines.push(filtered);
            return Ok(Some(block(&lines)));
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
            ("split", [by]) if crate::types::shared_str(self.check.expr_ty(by)) => {
                // The pattern can reassign the binding that supplied the input.
                // Capture the text before the pattern and own each returned field.
                let input = self.unique_local(format!("baInput{n}"));
                let text = self.expr(receiver)?;
                let separator = self.expr(by)?;
                self.helper("baSplitOwned");
                return Ok(Some(block(&[
                    format!("let {input}: str = ({text})[0..].clone()"),
                    format!("baSplitOwned({input}, {separator})"),
                ])));
            }
            ("lines", []) => {
                self.helper("baLines");
                return Ok(Some(format!("baLines({})", self.expr(receiver)?)));
            }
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
