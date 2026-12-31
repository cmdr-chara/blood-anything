//! Keep the adapter's choices and error mapping in Blood. Each provider
//! operation corresponds to one resolved public method of the dependency.
use super::*;
mod buffer;

impl<'tcx> Lower<'_, 'tcx> {
    fn png_operation(&self, id: DefId, receiver: Ty<'tcx>, owner: &str, name: &str) -> bool {
        let tcx = self.tcx;
        !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "png"
            && tcx.def_kind(id) == DefKind::AssocFn
            && tcx.item_name(id).as_str() == name
            && tcx.trait_of_assoc(id).is_none()
            && tcx.visibility(id).is_public()
            && !tcx.fn_sig(id).skip_binder().safety().is_unsafe()
            && !track_caller(tcx, id)
            && tcx.generics_of(id).own_params.is_empty()
            && receiver.ty_adt_def().is_some_and(|def| {
                def.did().krate == id.krate
                    && tcx.def_path_str(def.did()) == owner
                    && tcx
                        .impl_of_assoc(id)
                        .is_some_and(|imp| tcx.type_of(imp).skip_binder().ty_adt_def() == Some(def))
            })
    }

    pub(super) fn png_info(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [w, h] = args else { return Ok(None) };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        let output = self.check.expr_ty(e);
        if !matches!(fun.kind, E::Path(_))
            || !self.png_operation(id, output, "png::Info", "with_size")
            || self.program.types.is_partial_view(output)
            || !args.iter().all(|arg| {
                self.check.expr_ty(arg) == self.tcx.types.u32
                    && self.check.expr_adjustments(arg).is_empty()
                    && self.parameter_index(arg).is_some()
            })
        {
            return Ok(None);
        }
        let info = self.ty(output)?;
        self.require_format_service(
            "BaPngInfo",
            format!("fn with_size(width: u32, height: u32) -> {info} from {{}};"),
        )?;
        Ok(Some(format!(
            "BaPngInfo.with_size({}, {})",
            self.expr(w)?,
            self.expr(h)?
        )))
    }
}

type Node<'tcx> = &'tcx Expr<'tcx>;

fn mapped<'tcx>(e: Node<'tcx>) -> Option<Node<'tcx>> {
    let E::Match(head, _, MatchSource::TryDesugar(_)) = e.kind else {
        return None;
    };
    let E::Call(_, [value]) = head.kind else {
        return None;
    };
    Some(value)
}

fn binding<'tcx>(stmt: &'tcx hir::Stmt<'tcx>) -> Option<(hir::HirId, Node<'tcx>)> {
    let StmtKind::Let(local) = stmt.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, slot, _, None) = local.pat.kind else {
        return None;
    };
    local.els.is_none().then_some((slot, mapped(local.init?)?))
}

impl<'tcx> Lower<'_, 'tcx> {
    // At a failing mutable method the writer still belongs to the caller.
    // Run the Rust conversion first, then drop the writer even on an error
    // (png::Writer's Drop can write IEND). Consuming calls do their own drop.
    fn png_map(&mut self, expr: Node<'tcx>, invoke: String, cleanup: &str) -> Code {
        let E::MethodCall(_, call, [mapper], _) = expr.kind else {
            return Err("PNG map_err".into());
        };
        let tcx = self.tcx;
        let method = self
            .check
            .type_dependent_def_id(expr.hir_id)
            .ok_or("PNG conversion")?;
        let (ok, error) = result_parts(tcx, self.check.expr_ty(call)).ok_or("PNG call result")?;
        let (success, target) =
            result_parts(tcx, self.check.expr_ty(expr)).ok_or("PNG mapped result")?;
        let wrapper = self.program.functions[&self.key]
            .error
            .clone()
            .ok_or("PNG channel")?;
        if tcx.item_name(method).as_str() != "map_err"
            || tcx.trait_of_assoc(method).is_some()
            || tcx.crate_name(method.krate).as_str() != "core"
            || ok != success
            || self.channel_error_ty() != Some(target)
            || !self.check.expr_adjustments(call).is_empty()
            || !matches!(mapper.kind, E::Path(_))
            || !matches!(*self.check.expr_ty(mapper).kind(), ty::FnDef(id, _) if id.is_local()
                && tcx.trait_of_assoc(id).is_none() && tcx.generics_of(id).count() == 0
                && !track_caller(tcx, id) && !tcx.fn_sig(id).skip_binder().safety().is_unsafe()
                && normalized_signature(tcx, Key::original(id)).is_ok_and(|sig| sig.inputs() == [error] && sig.output() == target))
        {
            return Err("PNG error mapping".into());
        }
        let failed = self.unique_local("baPngFailure".into());
        let mapped = self.unique_local("baPngMapped".into());
        let payload = self.unique_local("baPngPayload".into());
        let result = self.unique_local("baPngResult".into());
        let value = self.map_err_conversion(mapper, target, &failed, &mut Vec::new())?;
        Ok(block(&[
            format!("let {result} = {invoke}"),
            format!(
                "match move {result} {{ .Ok({payload}) => {payload}, .Err({failed}) => {{ let {mapped} = {value}\n{cleanup}fail {wrapper} {{ value: {mapped} }} }} }}"
            ),
        ]))
    }

    fn png_method(
        &self,
        site: Node<'tcx>,
        binding: hir::HirId,
        owner: Ty<'tcx>,
        name: &str,
        consume: bool,
    ) -> Result<&'tcx [Expr<'tcx>], String> {
        let E::MethodCall(_, receiver, args, _) = site.kind else {
            return Err("PNG method".into());
        };
        let method = self
            .check
            .type_dependent_def_id(site.hir_id)
            .ok_or("PNG method target")?;
        let path = if matches!(name, "write_image_data" | "finish") {
            "png::Writer"
        } else {
            "png::Encoder"
        };
        if !self.png_operation(method, owner, path, name)
            || self.expr_local(receiver) != Some(binding)
            || self.check.expr_ty(receiver) != owner
            || !self.check.expr_adjustments(site).is_empty()
            || if consume {
                !self.check.expr_adjustments(receiver).is_empty()
            } else {
                !matches!(self.check.expr_adjustments(receiver), [adj] if matches!(adj.kind, Adjust::Borrow(_))
                    && matches!(adj.target.kind(), ty::Ref(_, t, hir::Mutability::Mut) if *t == owner))
            }
        {
            return Err(format!("PNG {name} receiver"));
        }
        Ok(args)
    }

    pub(super) fn png_stream(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        index: usize,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let [start, config @ .., header, data] = &b.stmts[index..] else {
            return Ok(false);
        };
        let Some((enc, init)) = binding(start) else {
            return Ok(false);
        };
        let E::MethodCall(_, open, [_], _) = init.kind else {
            return Ok(false);
        };
        let E::Call(fun, [stream, info]) = open.kind else {
            return Ok(false);
        };
        let tcx = self.tcx;
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(false);
        };
        let Some((encoder, err)) = result_parts(tcx, self.check.expr_ty(open)) else {
            return Ok(false);
        };
        if !self.png_operation(id, encoder, "png::Encoder", "with_info") {
            return Ok(false);
        }
        let body = tcx.hir_body_owned_by(self.id.expect_local());
        let E::Field(base, _) = stream.kind else {
            return Err("PNG stream ownership".into());
        };
        let sink = self.check.expr_ty(stream);
        let info_ty = self.check.expr_ty(info);
        if !self.key.is_original()
            || !matches!(body.value.kind, E::Block(root, None) if root.hir_id == b.hir_id)
            || !matches!(fun.kind, E::Path(_))
            || !sink.is_param(0)
            || self.parameter_index(base) != Some(0)
            || self.check.expr_ty(base).is_ref()
            || !self.program.functions[&self.key].owned.contains(&0)
            || self.expr_local(info).is_none()
            || !matches!(encoder.kind(),ty::Adt(_, args) if args.types().eq([sink]))
            || !info_ty.ty_adt_def().is_some_and(|d| {
                d.did().krate == id.krate && tcx.def_path_str(d.did()) == "png::Info"
            })
            || self.program.types.is_partial_view(info_ty)
            || !err.ty_adt_def().is_some_and(|d| {
                d.did().krate == id.krate && tcx.def_path_str(d.did()) == "png::EncodingError"
            })
            || !self.program.types.io_error_enum(err)
            || [base, stream, info, open]
                .iter()
                .any(|e| !self.check.expr_adjustments(e).is_empty())
        {
            return Err("PNG stream arguments".into());
        }
        let error = self.ty(err)?;
        let enc_name = self.local_name(enc);
        let mut methods = vec![format!(
            "fn with_info(move sink: u64, move info: {}) -> std.Result<u64, {error}> from {{}};",
            self.ty(info_ty)?
        )];
        let value = format!(
            "BaPngStream.with_info(move BaPngSink.token(move {}), move {})",
            self.expr(stream)?,
            self.expr(info)?
        );
        lines.push(format!(
            "let {enc_name}: u64 = {}",
            self.png_map(init, value, "")?
        ));

        for stmt in config {
            let (action, optional) = match stmt.kind {
                StmtKind::Semi(e) => (e, None),
                StmtKind::Expr(e)
                    if let E::If(condition, yes, None) = e.kind
                        && let E::Let(test) = condition.kind
                        && let Some(binding) = self.some_binding(test.pat)
                        && let E::Block(then, None) = yes.kind
                        && then.expr.is_none()
                        && let [item] = then.stmts
                        && let StmtKind::Semi(action) = item.kind
                        && self.check.expr_adjustments(test.init).is_empty()
                        && (self.expr_local(test.init).is_some()
                            || matches!(test.init.kind, E::Field(owner, _) if self.parameter_index(owner) == Some(0)
                            && self.check.expr_adjustments(owner).is_empty())) =>
                {
                    (action, Some((test.init, binding)))
                }
                _ => return Err("PNG configuration statement".into()),
            };
            let (arg, code) = if let Some(mapped) = mapped(action) {
                let E::MethodCall(_, call, [_], _) = mapped.kind else {
                    return Err("PNG metadata mapping".into());
                };
                let [key, text] = self.png_method(call, enc, encoder, "add_itxt_chunk", false)?
                else {
                    return Err("PNG text inputs".into());
                };
                if result_parts(tcx, self.check.expr_ty(call)) != Some((tcx.types.unit, err))
                    || self.expr_local(text).is_none()
                    || ![key, text].iter().all(|arg| {
                        self.check.expr_adjustments(arg).is_empty()
                            && self.check.expr_ty(arg).ty_adt_def().is_some_and(|def| {
                                tcx.is_lang_item(def.did(), crate::LangItem::String)
                            })
                    })
                    || !matches!(key.kind, E::MethodCall(_, s, [], _) if matches!(s.kind, E::Path(_)) && crate::types::shared_str(self.check.expr_ty(s))
                        && self.check.type_dependent_def_id(key.hir_id).is_some_and(|id| tcx.crate_name(id.krate).as_str()=="alloc" && tcx.item_name(id).as_str()=="to_string"))
                {
                    return Err("PNG text arguments".into());
                }
                methods.push(format!("fn add_itxt_chunk(mut token: u64, move key: str, move text: str) -> std.Result<(), {error}> from {{}};"));
                methods.push("fn drop_encoder(move token: u64);".into());
                let invoke = format!(
                    "BaPngStream.add_itxt_chunk(mut {enc_name}, move {}, move {})",
                    self.expr(key)?,
                    self.expr(text)?
                );
                (
                    text,
                    self.png_map(
                        mapped,
                        invoke,
                        &format!("BaPngStream.drop_encoder(move {enc_name})\n"),
                    )?,
                )
            } else {
                let method = self
                    .check
                    .type_dependent_def_id(action.hir_id)
                    .ok_or("PNG setter")?;
                let name = tcx.item_name(method);
                let name = name.as_str();
                let expected = match name {
                    "set_color" => "png::ColorType",
                    "set_depth" => "png::BitDepth",
                    "set_compression" => "png::Compression",
                    "set_deflate_compression" => "png::DeflateCompression",
                    "set_filter" => "png::Filter",
                    _ => return Err("PNG setter name".into()),
                };
                let [arg] = self.png_method(action, enc, encoder, name, false)? else {
                    return Err("PNG setter arity".into());
                };
                let t = self.check.expr_ty(arg);
                if self.expr_local(arg).is_none()
                    || !self.check.expr_ty(action).is_unit()
                    || !self.check.expr_adjustments(arg).is_empty()
                    || !t.ty_adt_def().is_some_and(|d| {
                        d.did().krate == id.krate && tcx.def_path_str(d.did()) == expected
                    })
                    || self.program.types.is_partial_view(t)
                    || !self.program.types.is_copy(t)
                {
                    return Err(format!("PNG {name} argument"));
                }
                methods.push(format!(
                    "fn {name}(mut token: u64, value: {});",
                    self.ty(t)?
                ));
                (
                    arg,
                    format!("BaPngStream.{name}(mut {enc_name}, {})", self.expr(arg)?),
                )
            };
            if let Some((source, binding)) = optional {
                if self.expr_local(arg) != Some(binding) {
                    return Err("PNG option payload".into());
                }
                lines.push(format!(
                    "match move {} {{ .Some({}) => {code}, .None => () }}",
                    self.expr(source)?,
                    self.local_name(binding)
                ));
            } else {
                lines.push(code);
            }
        }

        let (output, create) = binding(header).ok_or("PNG writer binding")?;
        let E::MethodCall(_, call, [_], _) = create.kind else {
            return Err("PNG header mapping".into());
        };
        let (writer, source) =
            result_parts(tcx, self.check.expr_ty(call)).ok_or("PNG header result")?;
        if source != err
            || !matches!(writer.kind(), ty::Adt(def, args) if def.did().krate == id.krate && args.types().eq([sink]))
            || !self
                .png_method(call, enc, encoder, "write_header", true)?
                .is_empty()
        {
            return Err("PNG header".into());
        }
        let out = self.local_name(output);
        methods.push(format!(
            "fn write_header(move token: u64) -> std.Result<u64, {error}> from {{}};"
        ));
        let header = self.png_map(
            create,
            format!("BaPngStream.write_header(move {enc_name})"),
            "",
        )?;
        lines.push(format!("let {out}: u64 = {header}"));
        let StmtKind::Semi(write) = data.kind else {
            return Err("PNG data statement".into());
        };
        let data = mapped(write).ok_or("PNG data propagation")?;
        let finish = b.expr.ok_or("PNG final call")?;
        for (expr, name) in [(data, "write_image_data"), (finish, "finish")] {
            let E::MethodCall(_, op, [_], _) = expr.kind else {
                return Err("PNG final mapping".into());
            };
            if result_parts(tcx, self.check.expr_ty(op)) != Some((tcx.types.unit, err)) {
                return Err("PNG write result".into());
            }
            let args = self.png_method(op, output, writer, name, name == "finish")?;
            let (signature, invoke, drop) = match args {
                [bytes]
                    if name == "write_image_data"
                        && self.parameter_index(bytes).is_some()
                        && crate::program::builtin_reborrow(self.check.expr_adjustments(bytes))
                        && tcx.erase_and_anonymize_regions(self.check.expr_ty(bytes))
                            == tcx.erase_and_anonymize_regions(
                                self.check.expr_ty_adjusted(bytes),
                            )
                        && matches!(*self.check.expr_ty(bytes).kind(),ty::Ref(_,t,hir::Mutability::Not) if matches!(*t.kind(),ty::Slice(u) if u == tcx.types.u8)) =>
                {
                    (
                        "mut token: u64, data: [u8]",
                        format!("mut {out}, {}", self.expr(bytes)?),
                        format!("BaPngStream.drop_writer(move {out})\n"),
                    )
                }
                [] if name == "finish" => ("move token: u64", format!("move {out}"), String::new()),
                _ => return Err("PNG write arguments".into()),
            };
            methods.push(format!(
                "fn {name}({signature}) -> std.Result<(), {error}> from {{}};"
            ));
            lines.push(self.png_map(expr, format!("BaPngStream.{name}({invoke})"), &drop)?);
        }
        methods.push("fn drop_writer(move token: u64);".into());
        let mut distinct = HashSet::new();
        methods.retain(|method| distinct.insert(method.clone()));
        self.require_format_service("BaPngStream", methods.join("\n    "))?;
        self.method_witnesses.push((
            rustc_span::Symbol::intern("BaPngSink"),
            tcx.mk_args(&[sink.into()]),
        ));
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaPngSink".into(),
            "pub trait BaPngSink {\n    fn token(move sink: Self) -> u64\n}".into(),
        );
        self.terminated_blocks.insert(b.hir_id);
        Ok(true)
    }
}
