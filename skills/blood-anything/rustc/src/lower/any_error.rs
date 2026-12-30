//! anyhow::Error keeps the messages of its chain. They are rendered when the
//! error is built, so only Display bodies without other effects are accepted.
//! Downcasts, sources and backtraces need the original values and stay TODO.
use super::*;

pub(crate) const DEBUG: &str =
    "// anyhow's report: the message, then the causes with every line indented.
fn baAnyErrorDebug(error: BaAnyError) -> str {
    let out = error.chain[0].clone()
    let count = error.chain.len()
    if count > 1 { out.push(\"\\n\\nCaused by:\") }
    let at = 1u64
    while at < count {
        let first = true
        for line in error.chain[at].split(\"\\n\") {
            out.push(\"\\n\")
            if first && count > 2 {
                let number: str = \"${at - 1}\"
                let pad = number.len()
                while pad < 5 {
                    out.push(\" \")
                    pad += 1
                }
                out.push(number)
                out.push(\": \")
            } else if count > 2 { out.push(\"       \") } else { out.push(\"    \") }
            out.push(line)
            first = false
        }
        at += 1
    }
    out
}";

impl<'tcx> Lower<'_, 'tcx> {
    // The text of one value, exactly as its Display writes it.
    fn any_error_text(&mut self, ty: Ty<'tcx>, value: String, site: &'tcx Expr<'tcx>) -> Code {
        let tcx = self.tcx;
        let ty = ty.peel_refs();
        let io = ty
            .ty_adt_def()
            .is_some_and(|def| crate::types::is_io_error(tcx, def.did()));
        let any = crate::types::any_error(tcx, ty);
        if ty.has_non_region_param()
            || !io && !any && !crate::program::quiet::quiet_display(tcx, ty)
        {
            return Err("anyhow message effects".into());
        }
        if self
            .program
            .types
            .has_observable_drop(ty, ty::TypingEnv::post_analysis(tcx, self.id))
        {
            return Err("anyhow payload drop".into());
        }
        if ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            return Ok(format!("({value}).clone()"));
        }
        let buf = self.unique_local(format!("baAnyText{}", site.hir_id.local_id.as_u32()));
        let mut lines = vec![format!("let {buf} = \"\".clone()")];
        let tr = tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .next()
            .ok_or("no fmt")?
            .def_id;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, fmt, tcx.mk_args(&[ty.into()]))
            .ok()
            .flatten()
            .ok_or("anyhow message Display")?;
        if instance.def_id().is_local() {
            let key = self.call_key(instance.def_id(), instance.args)?;
            let text = self.fmt_debug_call(key, value)?;
            lines.push(format!("{buf}.push({text})"));
        } else {
            self.fmt_push_typed(
                &buf,
                ty,
                value,
                site,
                None,
                FmtCtor::Display,
                &[],
                &[],
                &mut lines,
            )?;
        }
        lines.push(buf);
        Ok(block(&lines))
    }

    // Into<anyhow::Error> for an error value: its text, when nothing says
    // that another error caused it.
    fn any_error_from(&mut self, ty: Ty<'tcx>, value: String, site: &'tcx Expr<'tcx>) -> Code {
        let tcx = self.tcx;
        if crate::types::any_error(tcx, ty) {
            return Ok(format!("move {value}"));
        }
        let io = ty
            .ty_adt_def()
            .is_some_and(|def| crate::types::is_io_error(tcx, def.did()));
        if !io {
            let error = tcx
                .get_diagnostic_item(rustc_span::Symbol::intern("Error"))
                .ok_or("no Error")?;
            let source = tcx
                .associated_items(error)
                .in_definition_order()
                .filter(|item| matches!(item.name().as_str(), "source" | "cause"))
                .map(|item| item.def_id)
                .collect::<Vec<_>>();
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            for method in source {
                let found = ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[ty.into()]))
                    .ok()
                    .flatten()
                    .ok_or("anyhow error source")?;
                if found.def_id() != method {
                    return Err("anyhow error source".into());
                }
            }
        }
        let text = self.any_error_text(ty, value, site)?;
        self.any_error_new(text)
    }

    fn any_error_new(&mut self, text: String) -> Code {
        self.program.types.any_error_used.set(true);
        Ok(format!("BaAnyError {{ chain: [{text}] }}"))
    }

    fn any_error_capture(&mut self, value: &'tcx Expr<'tcx>) -> Code {
        if self.expr_is_value_result(value) {
            self.expr(value)
        } else {
            self.capture_result(value)
        }
    }

    pub(super) fn any_error_question(&mut self, value: &'tcx Expr<'tcx>, source: Ty<'tcx>) -> Code {
        let wrapper = self.program.functions[&self.key]
            .error
            .clone()
            .ok_or("conversion outside Result function")?;
        let captured = self.any_error_capture(value)?;
        let suffix = value.hir_id.local_id.as_u32();
        let cap = self.unique_local(format!("baAnyCap{suffix}"));
        let payload = self.unique_local(format!("baAnyOk{suffix}"));
        let failed = self.unique_local(format!("baAnyErr{suffix}"));
        let error = self.any_error_from(source, failed.clone(), value)?;
        Ok(block(&[
            format!("let {cap} = {captured}"),
            format!(
                "match move {cap} {{ .Ok({payload}) => {payload}, .Err({failed}) => fail {wrapper} {{ value: {error} }} }}"
            ),
        ]))
    }

    pub(super) fn any_error_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if id.is_local() || tcx.crate_name(id.krate).as_str() != "anyhow" {
            return Ok(None);
        }
        let out = self.check.expr_ty(e);
        if crate::types::any_error(tcx, out) {
            let path = tcx.def_path_str(id);
            let name = tcx.item_name(id);
            return match (name.as_str(), args) {
                ("must_use", [error]) => self.expr(error).map(Some),
                ("format_err", [message]) => {
                    let Some((tokens, ctors, values)) = self.fmt_parse_write(message) else {
                        return Err("anyhow message shape".into());
                    };
                    let buf = self.unique_local(format!("baAnyText{}", e.hir_id.local_id.as_u32()));
                    let mut lines = vec![format!("let {buf} = \"\".clone()")];
                    self.fmt_emit(&buf, &tokens, ctors, values, &mut lines)?;
                    lines.push(buf);
                    self.any_error_new(block(&lines)).map(Some)
                }
                ("msg", [message]) => self.any_error_message(message, false).map(Some),
                ("new", [_, message]) if path.contains("kind::Adhoc::") => {
                    self.any_error_message(message, false).map(Some)
                }
                ("new", [_, error]) if path.contains("kind::Trait::") => {
                    self.any_error_message(error, true).map(Some)
                }
                ("new", [error]) => self.any_error_message(error, true).map(Some),
                ("context", [error, context]) => {
                    let suffix = e.hir_id.local_id.as_u32();
                    let kept = self.unique_local(format!("baAnyErr{suffix}"));
                    let text = self.unique_local(format!("baAnyContext{suffix}"));
                    let error = self.expr(error)?;
                    let context = self.any_error_operand(context)?;
                    Ok(Some(block(&[
                        format!("let {kept} = {error}"),
                        format!("let {text}: str = {context}"),
                        any_error_insert(&kept, &text),
                        kept,
                    ])))
                }
                _ => Err(format!("call to {path}")),
            };
        }
        let [receiver, context] = args else {
            return Ok(None);
        };
        let name = tcx.item_name(id);
        let lazy = name.as_str() == "with_context";
        let Some((_, error)) = result_parts(tcx, out) else {
            return Ok(None);
        };
        if !crate::types::any_error(tcx, error) || !lazy && name.as_str() != "context" {
            return Ok(None);
        }
        let suffix = e.hir_id.local_id.as_u32();
        let text = self.unique_local(format!("baAnyContext{suffix}"));
        let cap = self.unique_local(format!("baAnyCap{suffix}"));
        let payload = self.unique_local(format!("baAnyOk{suffix}"));
        let failed = self.unique_local(format!("baAnyErr{suffix}"));
        let kept = self.unique_local(format!("baAnyKept{suffix}"));
        let result = self.unique_local(format!("baAnyResult{suffix}"));
        let input = self.check.expr_ty(receiver);
        let source = result_parts(tcx, input).map(|pair| pair.1);
        let captured = if source.is_some() {
            self.any_error_capture(receiver)?
        } else {
            self.expr(receiver)?
        };
        let mut lines = vec![format!("let {cap} = {captured}")];
        let mut failure = Vec::new();
        if lazy {
            let E::Closure(closure) = context.kind else {
                return Err("anyhow context callback".into());
            };
            let body = tcx.hir_body(closure.body).value;
            let ty = self.check.expr_ty(body);
            let value = self.unique_local(format!("baAnyMessage{suffix}"));
            let code = self.inline_closure_body(closure, [], &mut failure)?;
            failure.push(format!("let {value} = {code}"));
            let message = self.any_error_text(ty, value, context)?;
            failure.push(format!("let {text}: str = {message}"));
        } else {
            let message = self.any_error_operand(context)?;
            lines.push(format!("let {text}: str = {message}"));
        }
        if let Some(source) = source {
            let error = self.any_error_from(source, failed.clone(), receiver)?;
            failure.push(format!("let {kept} = {error}"));
            failure.push(any_error_insert(&kept, &text));
            failure.push(format!(".Err(move {kept})"));
        } else {
            let error = self.any_error_new(format!("move {text}"))?;
            failure.push(format!(".Err({error})"));
        }
        let ty = self.ty(out)?;
        let (ok, err) = if source.is_some() {
            (format!(".Ok({payload})"), format!(".Err({failed})"))
        } else {
            (format!(".Some({payload})"), ".None".into())
        };
        lines.push(format!(
            "let {result}: {ty} = match move {cap} {{ {ok} => .Ok(move {payload}), {err} => {} }}",
            block(&failure)
        ));
        lines.push(result);
        self.std_results.insert(e.hir_id);
        Ok(Some(block(&lines)))
    }

    fn any_error_operand(&mut self, message: &'tcx Expr<'tcx>) -> Code {
        let value = self.unique_local(format!("baAnyMessage{}", message.hir_id.local_id.as_u32()));
        let code = self.expr(message)?;
        let text = self.any_error_text(self.check.expr_ty(message), value.clone(), message)?;
        Ok(block(&[format!("let {value} = {code}"), text]))
    }

    fn any_error_message(&mut self, message: &'tcx Expr<'tcx>, error: bool) -> Code {
        if !error {
            let text = self.any_error_operand(message)?;
            return self.any_error_new(text);
        }
        let value = self.unique_local(format!("baAnyMessage{}", message.hir_id.local_id.as_u32()));
        let code = self.expr(message)?;
        let made = self.any_error_from(self.check.expr_ty(message), value.clone(), message)?;
        Ok(block(&[format!("let {value} = {code}"), made]))
    }
}

fn any_error_insert(error: &str, text: &str) -> String {
    format!(
        "match (try {error}.chain.insert(0, move {text})) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
    )
}
