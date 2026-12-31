use rustc_middle::ty::TypeVisitableExt;
use super::{Code, Lower, block, literal_condition, with_setup};
use crate::program::{local_path_binding, strip_trivial_hir};
use hir::intravisit::{self, Visitor};
use hir::{BinOpKind, Expr, ExprKind as E, PatKind, StmtKind};
use rustc_ast::LitKind;
use rustc_middle::ty::{self, Ty};
use rustc_span::def_id::DefId;

impl<'tcx> Lower<'_, 'tcx> {
    // Defunctionalize a range map only when the entire callback computes
    // data[i * stride .. i * stride + width] with builtin usize operators.
    // Arithmetic and bounds checks must remain lazy, including for empty
    // ranges and zero strides.
    pub(super) fn strided_slices(&mut self, expr: &'tcx Expr<'tcx>, element: Ty<'tcx>) -> Code {
        let E::Call(_, [map]) = expr.kind else { return Err("window result".into()) };
        let E::MethodCall(_, range, [callback], _) = map.kind else { return Err("window map".into()) };
        let E::Closure(closure) = callback.kind else { return Err("window closure".into()) };
        let body = self.tcx.hir_body(closure.body);
        let [index] = body.params else { return Err("window index".into()) };
        let PatKind::Binding(hir::BindingMode::NONE, at, _, None) = index.pat.kind else {
            return Err("window index binding".into());
        };
        let E::Block(window, None) = body.value.kind else { return Err("window body".into()) };
        let [stmt] = window.stmts else { return Err("window effects".into()) };
        let StmtKind::Let(local) = stmt.kind else { return Err("window offset".into()) };
        let PatKind::Binding(hir::BindingMode::NONE, offset, _, None) = local.pat.kind else {
            return Err("window offset binding".into());
        };
        let E::Binary(mul, row, stride) = local.init.ok_or("missing offset")?.kind else {
            return Err("window step".into());
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) =
            window.expr.ok_or("missing window")?.kind else { return Err("window borrow".into()) };
        let E::Index(data, span, _) = place.kind else { return Err("window indexing".into()) };
        let E::Struct(_, [start, end], hir::StructTailExpr::None) = span.kind else {
            return Err("window range".into());
        };
        let E::Binary(add, base, width) = end.expr.kind else { return Err("window length".into()) };
        if !self.iterator_method(map, "map") || !self.check.expr_adjustments(range).is_empty()
            || !matches!(self.check.expr_ty(span).kind(), ty::Adt(def, _)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Range))
            || start.ident.name.as_str() != "start" || end.ident.name.as_str() != "end"
            || mul.node != BinOpKind::Mul || add.node != BinOpKind::Add
            || self.expr_local(row) != Some(at) || self.expr_local(start.expr) != Some(offset)
            || self.expr_local(base) != Some(offset)
            || ![row, stride, base, width].iter().all(|e| self.check.expr_ty(e).is_usize()
                && self.expr_local(e).is_some() && self.check.expr_adjustments(e).is_empty())
            || [stride, width].iter().any(|e| matches!(self.expr_local(e), Some(id) if id == at || id == offset))
        {
            return Err("unproven strided slice calculation".into());
        }
        let mut setup = Vec::new();
        let Some((front, end, false)) = self.range_bounds(range, &mut setup)? else {
            return Err("window iterator domain".into());
        };
        let data = self.expr(data)?;
        let stride = self.expr(stride)?;
        let width = self.expr(width)?;
        let item = self.ty(element)?;
        self.program.types.witness_declarations.borrow_mut().insert("BaStridedSlices".into(),
            r#"pub struct BaStridedSlices<T> { data: [T], front: u64, end: u64, stride: u64, width: u64 }

pub fn baStridedNext<T>(mut cursor: BaStridedSlices<T>) -> Option<[T]> from { cursor } {
    if cursor.front >= cursor.end { return .None }
    let at = cursor.front
    cursor.front = at + 1u64
    let start = at * cursor.stride
    .Some(cursor.data[start..start + cursor.width])
}"#.into());
        setup.push(format!("Option<BaStridedSlices<{item}>>.Some(BaStridedSlices<{item}> {{ data: {data}, front: {front}, end: {end}, stride: {stride}, width: {width} }})"));
        Ok(block(&setup))
    }
}

// The width computation can operate on a logical count exactly when the
// constructor never observes the backing elements. Keep all length checks.
struct ChunkLengths<'tcx> {
    tcx: ty::TyCtxt<'tcx>,
    check: &'tcx ty::TypeckResults<'tcx>,
    root: hir::HirId,
    receiver: hir::HirId,
    reads: Vec<hir::HirId>,
    invalid: bool,
}

impl<'tcx> Visitor<'tcx> for ChunkLengths<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if e.hir_id == self.receiver {
            return;
        }
        if let E::MethodCall(_, input, [], _) = e.kind
            && local_path_binding(self.check, input) == Some(self.root)
            && self.check.type_dependent_def_id(e.hir_id)
                .is_some_and(|id| crate::program::inherent_slice_method(self.tcx, id, &["len"]))
        {
            self.reads.push(e.hir_id);
            return;
        }
        if matches!(e.kind, E::Closure(..)) || local_path_binding(self.check, e) == Some(self.root) {
            self.invalid = true;
        }
        intravisit::walk_expr(self, e);
    }
}

fn shared_ref_to<'tcx>(part: Ty<'tcx>, target: Ty<'tcx>) -> bool {
    matches!(part.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == target)
}

fn pair_shape<'tcx>(item: Ty<'tcx>) -> Option<(Ty<'tcx>, Ty<'tcx>)> {
    let ty::Tuple(fields) = item.kind() else {
        return None;
    };
    (fields.len() == 2).then(|| (fields[0], fields[1]))
}

fn cursor_binding(body: &hir::Body<'_>) -> Option<hir::HirId> {
    let [param] = body.params else {
        return None;
    };
    match param.pat.kind {
        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => Some(key),
        _ => None,
    }
}

// A field taken away from the wrapper would lose its separate slice.
// Accept only the cursor operations which consume both parts together.
struct ChunkUses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    unsupported: bool,
}

impl<'tcx> Visitor<'tcx> for ChunkUses<'_, '_, 'tcx> {
    fn visit_pat(&mut self, pat: &'tcx hir::Pat<'tcx>) {
        if matches!(pat.kind, PatKind::Struct(..) | PatKind::TupleStruct(..))
            && self.lower.chunk_wrapper(self.lower.check.pat_ty(pat))
        {
            self.unsupported = true;
        }
        intravisit::walk_pat(self, pat);
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        let lower = self.lower;
        if let E::MethodCall(_, receiver, [], _) = expr.kind
            && let Some(base) = lower.chunk_base(receiver)
            && local_path_binding(&lower.check, base).is_some()
            && let Some(method) = lower.check.type_dependent_def_id(expr.hir_id)
            && let Some(owner) = lower.tcx.trait_of_assoc(method)
            && lower.cursor_trait_method(owner, lower.tcx.item_name(method).as_str())
            && lower.check.node_args(expr.hir_id).type_at(0) == lower.check.expr_ty(receiver)
        {
            return;
        }
        // DebugStruct::field only borrows the cursor. Keep checking
        // earlier fields and the builder receiver for other uses.
        if let E::MethodCall(_, receiver, [label, value], _) = expr.kind
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, field) = value.kind
            && lower.chunk_base(field).is_some_and(|base| lower.expr_local(base).is_some())
            && lower.check.expr_ty(field).ty_adt_def()
                .is_some_and(|def| crate::types::is_chunks_exact_mut(lower.tcx, def.did()))
            && let Some(method) = lower.check.type_dependent_def_id(expr.hir_id)
            && lower.standard_debug_method(method)
            && lower.tcx.item_name(method).as_str() == "field"
            && crate::types::dynamic(lower.check.expr_ty_adjusted(value))
                .is_some_and(|tr| lower.tcx.is_diagnostic_item(rustc_span::sym::Debug, tr))
        {
            self.visit_expr(receiver);
            self.visit_expr(label);
            return;
        }
        match expr.kind {
            E::Closure(closure) => self.visit_body(lower.tcx.hir_body(closure.body)),
            E::Field(base, _) if lower.chunk_wrapper(lower.check.expr_ty_adjusted(base)) => {
                self.unsupported = true;
            }
            E::Struct(_, _, hir::StructTailExpr::Base(_))
                if lower.chunk_wrapper(lower.check.expr_ty(expr)) => self.unsupported = true,
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub(super) fn mapped_item_view(&mut self, proof: crate::program::MappedItem<'tcx>) -> Code {
        use crate::program::MappedLoan;
        let (cursor, reverse) = match proof.loan {
            MappedLoan::Item { cursor, reverse } => (cursor, reverse),
            MappedLoan::Slice { source, iterator } => {
                return self.mapped_chunk_view(proof, source, iterator);
            }
        };
        let mut lines = Vec::new();
        let place = self.exclusive_place(cursor, &mut lines)?.ok_or("mutable slice cursor")?;
        let output = &self.program.functions[&self.key].output;
        let at = self.unique_local("baItemIndex".into());
        let mut fields = Vec::new();
        for (index, field) in proof.fields.iter().enumerate() {
            if index == proof.item {
                // A generic sub-slice cannot carry write authority through a
                // Blood return. Lend the original slice and the proved index.
                let item = self.check.expr_ty_adjusted(field);
                fields.push(if item.has_non_region_param() {
                    format!("({place}.0, {at})")
                } else {
                    format!("{place}.0[{at}..({at} + 1)]")
                });
            } else {
                fields.push(self.expr(field)?);
            }
        }
        let (position, advance) = if reverse {
            (format!("{place}.1.1 - 1"), format!("{place}.1.1 -= 1"))
        } else {
            (format!("{place}.1.0"), format!("{place}.1.0 += 1"))
        };
        let step = block(&[
            format!("let {at} = {position}"),
            advance,
            format!("{output}.Some(({}))", fields.join(", ")),
        ]);
        lines.push(format!("if {place}.1.0 >= {place}.1.1 {{ {output}.None }} else {step}"));
        Ok(block(&lines))
    }

    fn mapped_chunk_view(
        &mut self,
        proof: crate::program::MappedItem<'tcx>,
        source: &'tcx Expr<'tcx>,
        iterator: hir::HirId,
    ) -> Code {
        // Let normal dispatch choose the concrete implementation, then
        // require its returned slice to be borrowed from this receiver.
        let before = self.calls.len();
        let call = self.expr(source)?;
        let [edge] = &self.calls[before..] else { return Err("unproven chunk producer".into()) };
        let function = &self.program.functions[&edge.target];
        if !function.mutable_view_output || function.shared_view_input != Some(0)
            || edge.origins.as_slice() != [Some(proof.input)]
        {
            return Err("unproven chunk origin".into());
        }
        let chunk = self.unique_local("baChunk".into());
        let mut tuple = Vec::new();
        for (index, expr) in proof.fields.iter().enumerate() {
            if index != proof.item {
                tuple.push(self.expr(expr)?);
                continue;
            }
            let E::Struct(_, fields, _) = expr.kind else { return Err("missing cursor record".into()) };
            let mut entries = Vec::new();
            for field in fields {
                let value = if field.expr.hir_id == iterator {
                    chunk.clone()
                } else {
                    self.expr(field.expr)?
                };
                entries.push(format!("{}: {value}", super::ident(field.ident)));
            }
            let record = self.constructor_name(expr)?;
            tuple.push(format!("{record} {{ {} }}", entries.join(", ")));
        }
        let output = &self.program.functions[&self.key].output;
        Ok(format!(
            "match {call} {{ .Some({chunk}) => {output}.Some(({})), .None => {output}.None }}",
            tuple.join(", ")
        ))
    }

    fn chunk_wrapper(&self, ty: Ty<'tcx>) -> bool {
        ty.peel_refs().ty_adt_def().is_some_and(|def| self.program.types.chunk_wrapper(def.did()))
    }

    fn chunk_base(&self, receiver: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::Field(base, _) = receiver.kind else { return None };
        self.chunk_wrapper(self.check.expr_ty(base)).then_some(base)
    }

    pub(crate) fn check_chunk_views(&self, body: &'tcx hir::Body<'tcx>) -> Result<(), String> {
        if !self.program.types.mutable_chunk_sources.is_empty() {
            let mut scan = ChunkUses { lower: self, unsupported: false };
            scan.visit_body(body);
            if scan.unsupported {
                return Err("detached mutable chunk field".into());
            }
        }
        Ok(())
    }

    pub(super) fn snapshot_holder_value(
        &mut self,
        holder: &crate::program::SnapshotHolder,
        fields: &'tcx [hir::ExprField<'tcx>],
        ty: Ty<'tcx>,
    ) -> Code {
        use crate::program::SnapshotSource;
        let def = ty.ty_adt_def().ok_or("missing owned cursor record")?;
        let name = format!("BaOwned_{}", self.program.types.name(def.did())?);
        let mut declarations = Vec::new();
        let mut entries = Vec::new();
        for field in fields {
            let label = crate::types::ident(field.ident);
            let (field_ty, value) = if field.expr.hir_id == holder.field {
                match holder.source {
                    SnapshotSource::Chunks(_) => ("BaOwnedChunks<T>".to_string(), self.expr(field.expr)?),
                    SnapshotSource::ParallelSlice(lender) => {
                        let E::MethodCall(_, input, [], _) = field.expr.kind else {
                            return Err("missing parallel cursor input".into());
                        };
                        let start = self.calls.len();
                        let data = self.expr(input)?;
                        if !self.calls[start..].iter().any(|call| call.target.id == lender
                            && self.program.functions[&call.target].snapshot_borrows)
                        {
                            return Err("missing owned slice snapshot".into());
                        }
                        ("Vec<T>".to_string(), data)
                    }
                }
            } else {
                (self.ty(self.check.expr_ty_adjusted(field.expr))?, self.expr(field.expr)?)
            };
            declarations.push(format!("{label}: {field_ty}"));
            entries.push(format!("{label}: {value}"));
        }
        self.program.types.witness_declarations.borrow_mut().insert(name.clone(),
            format!("pub struct {name}<T> {{ {} }}", declarations.join(", ")));
        let output = &self.program.functions[&self.key].output;
        Ok(format!("{output} {{ {} }}", entries.join(", ")))
    }

    fn projected_chunk_width(&self, factory: DefId) -> Code {
        use crate::program::{Function, Key};
        let key = Key::original(factory);
        let f = self.program.functions.get(&key).ok_or("missing chunk constructor")?;
        let source = &self.program.types.mutable_chunk_sources[&factory];
        let body = self.tcx.hir_body_owned_by(factory.expect_local());
        if body.params.len() != f.params.len() || self.tcx.fn_sig(factory).skip_binder().safety().is_unsafe() {
            return Err("unsupported chunk constructor".into());
        }
        let E::Block(block, _) = body.value.kind else { return Err("chunk constructor block".into()) };
        let tail = block.expr.ok_or("chunk constructor result")?;
        let E::Struct(_, [field], _) = tail.kind else { return Err("chunk constructor record".into()) };
        let E::MethodCall(_, receiver, [width], _) = field.expr.kind else {
            return Err("chunk constructor width".into());
        };
        let check = self.tcx.typeck_body(body.id());
        let root = local_path_binding(check, receiver).ok_or("chunk constructor slice")?;
        let mut scan = ChunkLengths {
            tcx: self.tcx, check, root, receiver: receiver.hir_id, reads: Vec::new(), invalid: false,
        };
        scan.visit_body(body);
        if scan.invalid {
            return Err("chunk constructor observes projected elements".into());
        }
        let mut params = f.params.clone();
        params[source.input].1 = "u64".into();
        let mut nested = Lower::new(self.program, key);
        for site in scan.reads {
            nested.expr_substitutions.insert(site, params[source.input].0.clone());
        }
        let value = nested.expr(width)?;
        nested.expr_substitutions.insert(source.constructor, value);
        let result = nested.expr(body.value)?;
        if nested.blocked.is_some() || nested.request.is_some() || !nested.operations.is_empty()
            || !nested.calls.is_empty() || !nested.method_witnesses.is_empty()
        {
            return Err("unsupported chunk metadata dependencies".into());
        }
        let helper = Function {
            name: format!("baChunkWidth_{}", f.name),
            params,
            output: "u64".into(),
            ..Function::default()
        };
        let code = helper.code(&nested.wrap_prologue(result), false, true, None, false);
        self.program.types.witness_declarations.borrow_mut().insert(helper.name.clone(), code);
        Ok(helper.name)
    }

    pub(super) fn projected_chunk_value(
        &mut self,
        factory: DefId,
        lender: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let function = &self.program.functions[&self.key];
        let view = function.field_slice.as_ref().ok_or("missing projected chunks")?;
        let input = self.program.types.mutable_chunk_sources[&factory].input;
        let helper = self.projected_chunk_width(factory)?;
        let mut lines = Vec::new();
        let mut params = Vec::new();
        let data = self.unique_local("baProjectedData".into());
        for (i, arg) in args.iter().enumerate() {
            if i == input {
                let slice = self.projected_slice_value(lender, view.args)?;
                lines.push(format!("let {data} = {slice}"));
                params.push(format!("{data}.len"));
            } else {
                let name = self.unique_local(format!("baChunkArg{i}"));
                let ty = self.ty(self.check.expr_ty_adjusted(arg))?;
                lines.push(format!("let {name}: {ty} = {}", self.value(arg)?));
                params.push(name);
            }
        }
        let size = self.unique_local("baChunkSize".into());
        lines.push(format!("let {size}: u64 = {helper}({})", params.join(", ")));
        lines.push(format!("assert {size} != 0"));
        lines.push(format!("{} {{ data: {data}, width: {size}, front: 0, back: 0 }}", function.output));
        self.program.types.witness_declarations.borrow_mut().insert("BaProjectedChunks".into(),
            "pub struct BaProjectedChunks<T, P> { data: BaSliceProjection<T, P>, width: u64, front: u64, back: u64 }".into());
        Ok(block(&lines))
    }

    pub(super) fn live_chunk_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        field: &'tcx hir::ExprField<'tcx>,
    ) -> Code {
        let E::MethodCall(_, receiver, [width], _) = field.expr.kind else {
            return Err("mutable chunk initializer".into());
        };
        let size = self.unique_local("baChunkSize".into());
        let data = self.expr(receiver)?;
        let cursor = self.ty(self.check.expr_ty(field.expr))?;
        let wrapper = self.constructor_name(e)?;
        let name = crate::types::ident(field.ident);
        Ok(block(&[
            format!("let {size}: u64 = {}", self.expr(width)?),
            format!("assert {size} != 0"),
            format!("{wrapper} {{ {name}: {cursor} {{ data: {data}[..], width: {size}, front: 0 }} }}"),
        ]))
    }

    // `Peekable` over an owned Vec cursor uses the same remaining-vector
    // representation. The standard constructor is the identity in that
    // representation; `peek` snapshots the first remaining element without
    // consuming it. This is exact for vec::IntoIter because the underlying
    // source is finite and inert, so whether the first item rests in the
    // lookahead slot or in the vector is unobservable.
    pub(super) fn vec_peekable_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        if !args.is_empty() || !matches!(name, "peekable" | "peek") {
            return Ok(None);
        }
        if name == "peekable" {
            if !self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            {
                return Ok(None);
            }
            let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
            if target != id {
                return Err("peekable iterator".into());
            }
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            if let Some(item) = self.program.types.slice_peekable_element(self.check.expr_ty(e)) {
                let E::MethodCall(_, source, [], _) = receiver.kind else {
                    return Err("slice lookahead source".into());
                };
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if !self.tcx.type_is_copy_modulo_regions(env, item)
                    || !self.check.type_dependent_def_id(receiver.hir_id).is_some_and(|id|
                        self.program.types.standard_slice_iter_constructor(id, receiver_ty))
                {
                    return Err("slice lookahead constructor".into());
                }
                let source_ty = self.check.expr_ty(source).peel_refs();
                let value = self.expr(source)?;
                let snapshot = if self.program.types.vec_element(source_ty) == Some(item) {
                    format!("({value}).clone()")
                } else if matches!(source_ty.kind(), ty::Slice(_) | ty::Array(..)) {
                    format!("(({value})[..]).to_vec()")
                } else {
                    return Err("slice lookahead receiver".into());
                };
                return Ok(Some(self.sequence_snapshot(e, self.ty(item)?, snapshot)));
            }
            let Some(item) = self.program.types.vec_into_iter_item(receiver_ty) else {
                return Ok(None);
            };
            if self.program.types.vec_peekable_item(self.check.expr_ty(e)) != Some(item) {
                return Err("peekable iterator item".into());
            }
            return Ok(Some(self.expr(receiver)?));
        }
        let Some(imp) = self.tcx.impl_of_assoc(id) else {
            return Ok(None);
        };
        let owner = self.tcx.type_of(imp).instantiate_identity().skip_normalization();
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if self.program.types.slice_peekable_element(receiver_ty).is_some()
            && owner.ty_adt_def() == receiver_ty.ty_adt_def()
        {
            return self.slice_terminal(e, receiver, name, args);
        }
        let Some(item) = self.program.types.vec_peekable_item(receiver_ty) else {
            return Ok(None);
        };
        let same_owner = matches!(
            (owner.kind(), receiver_ty.kind()),
            (ty::Adt(owner_def, _), ty::Adt(receiver_def, _))
                if owner_def.did() == receiver_def.did()
        );
        if !same_owner {
            return Ok(None);
        }
        let ty::Adt(option, option_args) = self.check.expr_ty(e).kind() else {
            return Err("peek output".into());
        };
        if !self.tcx.is_lang_item(option.did(), crate::LangItem::Option) {
            return Err("peek output".into());
        }
        let payload = option_args.type_at(0);
        if !matches!(payload.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == item) {
            return Err("peek output".into());
        }
        if !matches!(item.kind(), ty::Param(_))
            && !self.program.types.snapshot_cloneable_data(item)
        {
            return Err("peek of a mutable element".into());
        }
        // The read is inlined at both the emptiness check and the payload
        // projection. Restrict it to a local place so the receiver cannot be
        // evaluated or consumed twice; other cursor expressions remain a
        // conservative unsupported case.
        if self.expr_local(receiver).is_none() {
            return Err("peek receiver".into());
        }
        let source = self.expr(receiver)?;
        let item_ty = self.program.types.blood(item)?;
        let result = format!(
            "if {source}.len() > 0 {{ Option<{item_ty}>.Some(({source}[0]).clone()) }} else {{ Option<{item_ty}>.None }}"
        );
        Ok(Some(result))
    }
    // Keep both kinds of short-lived slice loans at the original index.
    // The closure cannot stash the reference or redirect it to another slot.
    pub(super) fn indexed_cursor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        arg: &'tcx Expr<'tcx>,
        default: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let (E::MethodCall(_, target, [index], _), E::Closure(closure)) = (receiver.kind, arg.kind)
        else {
            return Ok(None);
        };
        let Some(get) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        let element = match self.check.expr_ty(target).peel_refs().kind() {
            ty::Array(t, _) => *t,
            // Blood treats the result of removal through a slice view as
            // borrowed from that view. Only observe such cursors in place.
            ty::Slice(t) if name == "map_or" => *t,
            ty::Adt(def, args)
                if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && self.program.types.global_allocator(args) =>
            {
                args.type_at(0)
            }
            _ => return Ok(None),
        };
        if !self.program.types.vec_into_iter(element)
            || self.program.types.borrowed(element)
            || !self.check.expr_ty(index).is_usize()
            || !self.local_field_place(target)
            || !self.tcx.closure_captures(closure.def_id).is_empty()
        {
            return Ok(None);
        }
        let body = self.tcx.hir_body(closure.body);
        let Some(key) = cursor_binding(body) else {
            return Ok(None);
        };
        let operation = strip_trivial_hir(body.value);
        let mut lines = Vec::new();
        let source = match name {
            "and_then"
                if self.inherent_slice_method(get, &["get_mut"])
                    && let E::MethodCall(_, cursor, [], _) = operation.kind
                    && local_path_binding(&self.check, cursor) == Some(key)
                    && self
                        .check
                        .type_dependent_def_id(operation.hir_id)
                        .is_some_and(|id| {
                            self.tcx.is_lang_item(id, crate::LangItem::IteratorNext)
                        }) =>
            {
                self.exclusive_place(target, &mut lines)?
                    .ok_or("cursor loan")?
            }
            "map_or"
                if self.inherent_slice_method(get, &["get"])
                    && self.cursor_observation(operation, key) =>
            {
                self.collection(target, true, &mut lines)?
            }
            _ => return Ok(None),
        };
        let n = e.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baAt{n}"));
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        let ty = self.ty(self.check.expr_ty(e))?;
        let missing = if let Some(value) = default {
            let fallback = self.unique_local(format!("baDefault{n}"));
            lines.push(format!("let {fallback}: {ty} = {}", self.expr(value)?));
            fallback
        } else {
            format!("{ty}.None")
        };
        let present = self.closure(arg, &[&format!("{source}[{at}]")], &mut lines)?;
        lines.push(format!(
            "if {at} < {source}.len() {{ {present} }} else {{ {missing} }}"
        ));
        Ok(Some(block(&lines)))
    }

    fn cursor_len(&self, e: &Expr<'tcx>, key: hir::HirId) -> bool {
        let E::MethodCall(_, cursor, [], _) = e.kind else {
            return false;
        };
        local_path_binding(&self.check, cursor) == Some(key)
            && self
                .check
                .type_dependent_def_id(e.hir_id)
                .is_some_and(|id| {
                    self.tcx.item_name(id).as_str() == "len"
                        && self
                            .tcx
                            .trait_of_assoc(id)
                            .is_some_and(|owner| self.exact_size_trait(owner))
                })
    }

    fn exact_size_trait(&self, owner: hir::def_id::DefId) -> bool {
        self.tcx
            .lang_items()
            .get(crate::LangItem::Iterator)
            .is_some_and(|iterator| iterator.krate == owner.krate)
            && self.tcx.item_name(owner).as_str() == "ExactSizeIterator"
    }

    fn cursor_observation(&self, e: &Expr<'tcx>, key: hir::HirId) -> bool {
        match e.kind {
            E::Binary(op, lhs, rhs) if op.node.is_comparison() => {
                self.cursor_len(lhs, key) && matches!(rhs.kind, E::Lit(_))
            }
            _ => self.cursor_len(e, key),
        }
    }

    // Rejected cursors must be empty, even for an opaque associated item
    // with drop glue. A check of "empty || keep" immediately before returning
    // the same primitive comparison proves this on every normal path.
    fn keeps_live_cursors(&self, body: &hir::Body<'tcx>, key: hir::HirId) -> bool {
        let E::Block(block, None) = body.value.kind else {
            return false;
        };
        let (Some(keep), [effects @ .., last]) = (block.expr, block.stmts) else {
            return false;
        };
        for stmt in effects {
            let StmtKind::Semi(effect) = stmt.kind else {
                return false;
            };
            if !matches!(effect.kind, E::AssignOp(op, x, y)
                if op.node.as_str() == "+=" && self.check.expr_ty(x).is_integral()
                && self.check.type_dependent_def_id(effect.hir_id).is_none()
                && matches!(x.kind, E::Path(_)) && matches!(y.kind, E::Lit(_)))
            {
                return false;
            }
        }
        let StmtKind::Semi(mut assertion) = last.kind else {
            return false;
        };
        // An inactive cfg!(debug_assertions) does not establish a fact.
        while let E::If(enabled, then, None) = assertion.kind
            && literal_condition(enabled) == Some(true)
            && let E::Block(block, None) = then.kind
            && let [stmt] = block.stmts
            && block.expr.is_none()
            && let StmtKind::Semi(inner) = stmt.kind
        {
            assertion = inner;
        }
        let E::If(condition, panic, None) = assertion.kind else {
            return false;
        };
        let E::Unary(hir::UnOp::Not, check) = strip_trivial_hir(condition).kind else {
            return false;
        };
        let E::Binary(or, empty, predicate) = check.kind else {
            return false;
        };
        let Some(comparison) = self.integer_comparison(keep) else {
            return false;
        };
        if or.node != BinOpKind::Or || self.integer_comparison(predicate) != Some(comparison) {
            return false;
        }
        let E::Call(fun, [message]) = strip_trivial_hir(panic).kind else {
            return false;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        if !self.tcx.is_lang_item(id, crate::LangItem::Panic) || !matches!(message.kind, E::Lit(_))
        {
            return false;
        }
        let E::Binary(eq, len, zero) = empty.kind else {
            return false;
        };
        eq.node == BinOpKind::Eq
            && self.cursor_len(len, key)
            && matches!(zero.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == 0))
    }

    fn integer_comparison(&self, e: &Expr<'tcx>) -> Option<(BinOpKind, hir::HirId, hir::HirId)> {
        let E::Binary(op, a, b) = e.kind else {
            return None;
        };
        if !op.node.is_comparison()
            || !self.check.expr_ty(a).is_integral()
            || self.check.expr_ty(a) != self.check.expr_ty(b)
        {
            return None;
        }
        Some((
            op.node,
            local_path_binding(&self.check, a)?,
            local_path_binding(&self.check, b)?,
        ))
    }

    pub(super) fn retain_cursors(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        closure: &'tcx hir::Closure<'tcx>,
    ) -> Code {
        let body = self.tcx.hir_body(closure.body);
        if !self.local_field_place(receiver)
            || !cursor_binding(body).is_some_and(|key| self.keeps_live_cursors(body, key))
        {
            return Err("unproven cursor removal".into());
        }
        let mut lines = Vec::new();
        let place = self
            .exclusive_place(receiver, &mut lines)?
            .ok_or("cursor receiver")?;
        let n = callback.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baAt{n}"));
        let gone = self.unique_local(format!("baGone{n}"));
        let predicate = self.closure(callback, &[&format!("{place}[{at}]")], &mut lines)?;
        // Commit each removal before the next check can panic. This leaves
        // both the retained prefix and the untouched suffix in Rust order.
        lines.push(format!("let {at}: u64 = 0"));
        let step = block(&[format!(
            "if {predicate} {{ {at} += 1 }} else {{ let {gone}: bool = (try {place}.remove({at})).is_ok() }}"
        )]);
        lines.push(format!("while {at} < {place}.len() {step}"));
        Ok(block(&lines))
    }
    // The chunk and remainder views share the same source. Re-reading a
    // fixed shared field must not invoke an overloaded Deref or move its Vec.
    fn shared_chunk_source(&self, receiver: &Expr<'tcx>) -> bool {
        let source = self.check.expr_ty(receiver);
        if matches!(source.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice()) {
            return self.fixed_local(receiver);
        }
        let E::Field(base, _) = receiver.kind else { return false };
        self.fixed_local(base)
            && self.local_field_place(receiver)
            && matches!(self.check.expr_ty(base).kind(), ty::Ref(_, _, hir::Mutability::Not))
            && matches!(source.kind(), ty::Adt(def, args)
                if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && self.program.types.global_allocator(args)
                    && args.type_at(0).is_primitive()
                    && !crate::types::wide_int(args.type_at(0)))
    }

    // Construct the finite remaining-sequence representation of an ordered
    // B-tree cursor. Shared iteration snapshots immutable data; owning
    // iteration moves the backing sequence. Extraction consumes the temporary
    // vector so owned keys/values are moved rather than cloned element-wise.
    pub(super) fn sequence_cursor_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        // Local character iterators can have a double-ended snapshot
        // representation. Only construct the escaping cursor for a direct return.
        if args.is_empty()
            && matches!(name, "chars" | "char_indices")
            && self.str_method(id, name)
            && self.check.expr_ty(receiver).peel_refs().is_str()
            && let Some(local) = self.id.as_local()
            && strip_trivial_hir(self.tcx.hir_body_owned_by(local).value).hir_id == e.hir_id
        {
            let text = self.expr(receiver)?;
            let chars = format!("(({text})[0..].clone(), 0u64)");
            if name == "chars" {
                return Ok(Some(chars));
            }
            let cursor = self.ty(self.check.expr_ty(e))?;
            return Ok(Some(format!("{cursor} {{ front_offset: 0u64, iter: {chars} }}")));
        }
        if let [width] = args
            && name == "chunks_exact"
            && self.inherent_slice_method(id, &[name])
            && self.shared_chunk_source(receiver)
        {
            let serial = e.hir_id.local_id.as_u32();
            let size = self.unique_local(format!("baChunkSize{serial}"));
            let end = self.unique_local(format!("baChunkEnd{serial}"));
            let data = self.expr(receiver)?;
            let cursor = self.ty(self.check.expr_ty(e))?;
            let setup = vec![
                format!("let {size}: u64 = {}", self.expr(width)?),
                format!("assert {size} != 0"),
                format!("let {end} = {data}.len() - {data}.len() % {size}"),
            ];
            let result = format!(
                "{cursor} {{ v: {data}[..{end}], rem: {data}[{end}..], chunk_size: {size}, front: 0u64, back: {end} }}"
            );
            return Ok(Some(with_setup(setup, result)));
        }
        if !args.is_empty()
            || !matches!(
                name,
                "iter" | "keys" | "values" | "into_iter" | "into_values"
            )
        {
            return Ok(None);
        }
        let owner = self.tcx.trait_of_assoc(id);
        if name == "into_iter" {
            if !owner.is_some_and(|tr| {
                self.tcx
                    .is_diagnostic_item(rustc_span::sym::IntoIterator, tr)
            }) {
                return Ok(None);
            }
        } else if owner.is_some() {
            return Ok(None);
        }
        let cursor_ty = self.check.expr_ty(e);
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if name == "into_iter"
            && let ty::Array(element, _) = *self.check.expr_ty(receiver).kind()
            && self.check.expr_adjustments(receiver).is_empty()
            && element.is_primitive()
            && self.program.types.contiguous_into_iter_item(cursor_ty) == Some(element)
        {
            // The standard owned array iterator starts with all N slots
            // initialized. Snapshot the receiver once, including for N = 0.
            let data = self.unique_local(format!("baArrayData{}", e.hir_id.local_id.as_u32()));
            let array_ty = self.ty(receiver_ty)?;
            let source = self.expr(receiver)?;
            return Ok(Some(block(&[
                format!("let {data}: {array_ty} = {source}"),
                format!("({data}[..]).to_vec()"),
            ])));
        }
        if name == "into_iter"
            && let Some(element) = self.program.types.tree_set_parts(receiver_ty)
            && self
                .program
                .types
                .tree_set_into_iter_item(cursor_ty)
                .is_some_and(|item| item == element)
        {
            // The consuming set cursor owns the same remaining sorted Vec as
            // the set representation. Moving it cannot alias the source.
            return Ok(Some(format!("move {}", self.expr(receiver)?)));
        }
        let Some(item) = self.program.types.sequence_cursor_item(cursor_ty) else {
            return Ok(None);
        };
        let Some((key, value)) = self.program.types.tree_map_parts(receiver_ty) else {
            return Ok(None);
        };
        if self.program.types.shared_table_cursor(cursor_ty) {
            // Creating a new snapshot reads both sides even for keys/values.
            // The cursor's own Copy subset only covers reads after creation.
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            for part in [key, value] {
                if matches!(part.kind(), ty::Param(_))
                    && !self.tcx.type_is_copy_modulo_regions(env, part)
                {
                    return Err("ordered cursor snapshot element".into());
                }
            }
        }
        let shape_ok = match name {
            "iter" => pair_shape(item)
                .is_some_and(|(k, v)| shared_ref_to(k, key) && shared_ref_to(v, value)),
            "keys" => shared_ref_to(item, key),
            "values" => shared_ref_to(item, value),
            "into_iter" => pair_shape(item).is_some_and(|(k, v)| k == key && v == value),
            "into_values" => item == value,
            _ => false,
        };
        if !shape_ok {
            return Err("ordered cursor item shape".into());
        }
        let ordered_key = key.is_integral()
            || key.is_bool()
            || key.is_char()
            || key.is_str()
            || key
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            // The cursor only walks the stored order, set by the insertions.
            || key.ty_adt_def()
                .is_some_and(|def| crate::types::is_std_path_buf(self.tcx, def.did()))
            || matches!(key.kind(), ty::Param(param)
                if self.program.functions[&self.key].ordered.contains(&param.index));
        if !ordered_key {
            return Err("ordered cursor key ordering".into());
        }
        let owned = matches!(name, "into_iter" | "into_values");
        if !owned && (self.handwritten_clone(key) || self.handwritten_clone(value)) {
            return Err("ordered cursor snapshot clone".into());
        }

        let item_ty = self.program.types.blood(item)?;
        let key_ty = self.program.types.blood(key)?;
        let value_ty = self.program.types.blood(value)?;
        let pair_ty = format!("({key_ty}, {value_ty})");
        let receiver = self.expr(receiver)?;
        let source = self.unique_local(format!("baSeqSource{}", e.hir_id.local_id.as_u32()));
        let input = if owned {
            format!("move {receiver}")
        } else {
            format!("({receiver}).clone()")
        };
        let mut lines = vec![format!("let {source}: Vec<{pair_ty}> = {input}")];
        let items = if matches!(name, "iter" | "into_iter") {
            source.clone()
        } else {
            let out = self.unique_local(format!("baSeqItems{}", e.hir_id.local_id.as_u32()));
            let pair = self.unique_local(format!("baSeqPair{}", e.hir_id.local_id.as_u32()));
            let (element_ty, field) = if name == "keys" {
                (key_ty, "0")
            } else {
                (value_ty, "1")
            };
            lines.push(format!("let {out}: Vec<{element_ty}> = []"));
            lines.push(format!(
                "while {source}.len() != 0 {}",
                block(&[
                    format!(
                        "let {pair}: {pair_ty} = match (try {source}.remove(0)) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}"
                    ),
                    format!("{out}.push({pair}.{field})"),
                ])
            ));
            out
        };
        lines.push(format!("BaSeqCursor<{item_ty}> {{ items: {items} }}"));
        Ok(Some(block(&lines)))
    }

    // Cursor movement consumes the remaining sequence in place. This preserves
    // fused ordered iteration exactly and never fabricates a reference into
    // the original map.
    fn cursor_trait_method(&self, owner: hir::def_id::DefId, name: &str) -> bool {
        match name {
            "next" | "size_hint" => self.tcx.is_lang_item(owner, crate::LangItem::Iterator),
            "next_back" => self.tcx.crate_name(owner.krate).as_str() == "core"
                && self.tcx.item_name(owner).as_str() == "DoubleEndedIterator",
            "len" => self.exact_size_trait(owner),
            _ => false,
        }
    }

    fn env_arg_next(&mut self, e: &Expr<'tcx>, place: &str) -> String {
        let suffix = e.hir_id.local_id.as_u32();
        let raw = self.unique_local(format!("baArgBytes{suffix}"));
        let text = self.unique_local(format!("baArgText{suffix}"));
        block(&[
            format!("let {raw} = if {place}.at == 0 {{ std.sys.Env.arg0_bytes() }} else {{ std.sys.Env.arg_bytes({place}.at - 1) }}"),
            format!("match {raw} {{ .None => Option<str>.None, .Some({text}) => {{
    {place}.at += 1
    Option<str>.Some(match (try {text}.to_str()) {{ .Ok(t) => t, .Err(_) => {{ assert false }} }})
}} }}"),
        ])
    }

    // Consume Args from the current cursor position. Reuse next so raw
    // arguments are validated one at a time, including the program name.
    pub(super) fn collect_env_args(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self.check.expr_ty(recv).ty_adt_def()
            .is_some_and(|def| crate::types::is_std_env_args(self.tcx, def.did()))
            || !element.ty_adt_def().is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            return Ok(None);
        }
        let init = self.expr(recv)?;
        self.effects.needs.insert("std.sys.Env".into());
        let place = self.unique_local("baArgs".into());
        let values = self.unique_local("baArguments".into());
        let next = self.env_arg_next(recv, &place);
        Ok(Some(block(&[
            format!("let {place} = {init}"),
            format!("let {values}: Vec<str> = []"),
            format!("loop {{ match {next} {{ .None => {{ break }}, .Some(arg) => {{ {values}.push(arg) }} }} }}"),
            values,
        ])))
    }

    pub(super) fn sequence_cursor_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: hir::def_id::DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        if !args.is_empty() {
            return Ok(None);
        }
        let cursor_ty = self.check.expr_ty(receiver).peel_refs();
        // Rust validates one argument per call and panics on invalid UTF-8
        // only when that argument is reached.
        if name == "next"
            && cursor_ty.ty_adt_def().is_some_and(|def| crate::types::is_std_env_args(self.tcx, def.did()))
            && self.tcx.trait_of_assoc(id).is_some_and(|tr| self.cursor_trait_method(tr, name))
            && self.expr_local(receiver).is_some()
        {
            self.ty(cursor_ty)?;
            self.effects.needs.insert("std.sys.Env".into());
            let place = self.direct_value(receiver)?;
            return Ok(Some(self.env_arg_next(e, &place)));
        }
        let text_drain = self.program.types.string_drain(cursor_ty)
            && matches!(self.check.expr_ty(receiver).kind(), ty::Ref(_, _, hir::Mutability::Mut))
            && self.expr_local(receiver).is_some();
        if text_drain
            && name == "as_str"
            && self.tcx.trait_of_assoc(id).is_none()
            && shared_ref_to(self.check.expr_ty(e), self.tcx.types.str_)
        {
            let cursor = self.direct_value(receiver)?;
            return Ok(Some(format!("({cursor}.0[{cursor}.1..])")));
        }
        let contiguous = self.program.types.contiguous_into_iter_item(cursor_ty).or_else(|| {
            if matches!(self.check.expr_ty(receiver).kind(), ty::Ref(_, _, hir::Mutability::Mut))
                && self.expr_local(receiver).is_some()
            {
                self.program.types.vec_drain_item(cursor_ty)
            } else {
                None
            }
        });
        // The cursor stores only the unconsumed elements. Its inherent as_slice
        // borrows exactly that range, even after alternating next/next_back.
        if name == "as_slice"
            && let Some(item) = contiguous
            && self.tcx.trait_of_assoc(id).is_none()
            && cursor_ty.ty_adt_def().is_some_and(|def| def.did().krate == id.krate)
            && shared_ref_to(self.check.expr_ty(e), Ty::new_slice(self.tcx, item))
            && self.expr_local(receiver).is_some()
        {
            return Ok(Some(format!("{}[..]", self.expr(receiver)?)));
        }
        if !matches!(name, "next" | "next_back" | "size_hint" | "len") {
            return Ok(None);
        }
        let Some(owner) = self.tcx.trait_of_assoc(id) else {
            return Ok(None);
        };
        if !self.cursor_trait_method(owner, name) {
            return Ok(None);
        }
        if name == "next"
            && let ty::Adt(def, _) = cursor_ty.kind()
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
            && let Some(key) = self.expr_local(receiver)
            && !self.chars_snapshots.contains(&key)
        {
            let indexed = crate::types::is_char_indices(self.tcx, def.did());
            if indexed || text_drain || Some(def.did()) == crate::types::str_chars_def(self.tcx) {
                let place = self.direct_value(receiver)?;
                let chars = if indexed { format!("{place}.iter") } else { place.clone() };
                let offset = self.unique_local(format!("baCharOffset{}", e.hir_id.local_id.as_u32()));
                let scalar = self.unique_local(format!("baScalar{}", e.hir_id.local_id.as_u32()));
                let output = self.ty(self.check.expr_ty(e))?;
                self.helper("baCharWidth");
                let mut lines = vec![
                    format!("let {offset}: u64 = {chars}.1"),
                    format!("if {offset} >= {chars}.0.len() {{ {output}.None }} else {{"),
                    format!("    let {scalar}: u32 = std.text.scalar_at({chars}.0, {offset})"),
                    format!("    {chars}.1 += baCharWidth({scalar})"),
                ];
                if indexed {
                    lines.push(format!("    {place}.front_offset = {chars}.1"));
                    lines.push(format!("    {output}.Some(({offset}, {scalar}))"));
                } else {
                    lines.push(format!("    {output}.Some({scalar})"));
                }
                lines.push("}".into());
                return Ok(Some(block(&lines)));
            }
        }
        if matches!(name, "len" | "size_hint")
            && self.program.types.mutable_slice_iter_element(cursor_ty).is_some()
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
        {
            let bounds = self.unique_local("baSliceBounds".into());
            let count = self.unique_local("baSliceCount".into());
            let result = if name == "len" {
                count.clone()
            } else {
                format!("({count}, Option<u64>.Some({count}))")
            };
            return Ok(Some(block(&[
                format!("let {bounds} = ({}).1", self.expr(receiver)?),
                format!("let {count}: u64 = {bounds}.1 - {bounds}.0"),
                result,
            ])));
        }
        // A direct return borrows the caller's exclusive cursor. Restrict
        // the loan to that cursor and advance before handing out the slice.
        if matches!(name, "next" | "next_back")
            && let ty::Adt(def, _) = cursor_ty.kind()
            && crate::types::is_chunks_exact_mut(self.tcx, def.did())
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
            && self.program.functions[&self.key].mutable_view_output
            && self.program.functions[&self.key].shared_view_input.is_some()
            && let Some(local) = self.id.as_local()
            && crate::program::direct_tail(self.tcx.hir_body_owned_by(local).value)
                .is_some_and(|tail| tail.hir_id == e.hir_id)
        {
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Ok(None);
            };
            let result = &self.program.functions[&self.key].output;
            let front = self.unique_local("baChunkFront".into());
            let width = self.unique_local("baChunkWidth".into());
            let end = self.unique_local("baChunkEnd".into());
            lines.push(format!("let {front} = {place}.front"));
            lines.push(format!("let {width} = {place}.width"));
            lines.push(format!("let {end} = {place}.data.len() / {width} - {place}.back"));
            let (side, at) = if name == "next" {
                ("front", front.clone())
            } else {
                ("back", format!("({end} - 1)"))
            };
            let lo = format!("({at} * {width})");
            let hi = format!("(({at} + 1) * {width})");
            let row = if self.chunk_base(receiver).is_some() {
                // Preserve the exclusive storage and carry the bounds into
                // the iterator assembled by mapped_chunk_view.
                format!("{result}.Some(({place}.data, ({lo}, {hi})))")
            } else {
                format!("{result}.Some({place}.data[{lo}..{hi}])")
            };
            let step = block(&[format!("{place}.{side} += 1"), row]);
            lines.push(format!("if {front} == {end} {{ {result}.None }} else {step}"));
            return Ok(Some(block(&lines)));
        }
        // Both exact cursors exclude the incomplete tail. The mutable
        // representation counts consumed chunks, not offsets into the slice.
        if let ty::Adt(def, _) = cursor_ty.kind()
            && (crate::types::is_chunks_exact(self.tcx, def.did())
                || (matches!(name, "len" | "size_hint")
                    && crate::types::is_chunks_exact_mut(self.tcx, def.did())))
            && self.check.node_args(e.hir_id).type_at(0) == cursor_ty
        {
            let serial = e.hir_id.local_id.as_u32();
            if matches!(name, "next" | "next_back") {
                let mut lines = Vec::new();
                let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                    return Ok(None);
                };
                let result = self.ty(self.check.expr_ty(e))?;
                let start = self.unique_local(format!("baChunkFront{serial}"));
                let end = self.unique_local(format!("baChunkBack{serial}"));
                lines.push(format!("let {start} = {place}.front"));
                lines.push(format!("let {end} = {place}.back"));
                let (advance, range) = if name == "next" {
                    (
                        format!("{place}.front = {start} + {place}.chunk_size"),
                        format!("{start}..{place}.front"),
                    )
                } else {
                    (
                        format!("{place}.back = {end} - {place}.chunk_size"),
                        format!("{place}.back..{end}"),
                    )
                };
                let value = format!(
                    "if {start} == {end} {{ {result}.None }} else {{\n    {advance}\n    {result}.Some({place}.v[{range}])\n}}"
                );
                return Ok(Some(with_setup(lines, value)));
            }
            let chunks = self.unique_local(format!("baChunks{serial}"));
            let mut lines = vec![format!("let {chunks} = {}", self.expr(receiver)?)];
            let len = if crate::types::is_chunks_exact_mut(self.tcx, def.did()) {
                format!("({chunks}.data.len() / {chunks}.width - {chunks}.front - {chunks}.back)")
            } else {
                format!("(({chunks}.back - {chunks}.front) / {chunks}.chunk_size)")
            };
            if name == "len" {
                return Ok(Some(with_setup(lines, len)));
            }
            let count = self.unique_local(format!("baChunkCount{serial}"));
            lines.push(format!("let {count}: u64 = {len}"));
            let hint = format!("({count}, Option<u64>.Some({count}))");
            return Ok(Some(with_setup(lines, hint)));
        }
        let (item, direct_vec) = if let Some(item) = self.program.types.sequence_cursor_item(cursor_ty) {
            (item, false)
        } else if let Some(item) = contiguous
            .or_else(|| self.program.types.tree_set_into_iter_item(cursor_ty))
            .or_else(|| self.program.types.vec_peekable_item(cursor_ty))
        {
            // The owned vector cursor is already represented by its remaining
            // Vec, so removal mutates that vector directly rather than going
            // through BaSeqCursor's `items` field.
            (item, true)
        } else {
            return Ok(None);
        };
        let item_ty = self.program.types.blood(item)?;
        let mut lines = Vec::new();
        let place = if matches!(name, "next" | "next_back") {
            match self.exclusive_place(receiver, &mut lines)? {
                Some(place) => place,
                // A cursor created only for this call is a temporary value in
                // Rust, so mutable `next` may consume it in place. Materialize
                // that temporary once; places behind references still require
                // write-through and are rejected above.
                None if matches!(receiver.kind, E::Call(..) | E::MethodCall(..))
                    && !self.check.expr_ty(receiver).is_ref() =>
                {
                    let temporary = self.unique_local(format!(
                        "baSeqTemporary{}",
                        e.hir_id.local_id.as_u32()
                    ));
                    lines.push(format!(
                        "let {temporary}: {} = {}",
                        self.ty(cursor_ty)?,
                        self.expr(receiver)?
                    ));
                    temporary
                }
                None => return Err("ordered cursor receiver place".into()),
            }
        } else {
            self.expr(receiver)?
        };
        let items = if direct_vec {
            place.clone()
        } else {
            format!("{place}.items")
        };
        let result = match name {
            "next" | "next_back" => {
                let out = self.unique_local(format!("baSeqOut{}", e.hir_id.local_id.as_u32()));
                let value = self.unique_local(format!("baSeqValue{}", e.hir_id.local_id.as_u32()));
                let index = if name == "next" {
                    "0".into()
                } else {
                    format!("{items}.len() - 1")
                };
                lines.push(format!(
                    "let {out}: Option<{item_ty}> = Option<{item_ty}>.None"
                ));
                lines.push(format!(
                    "if {items}.len() != 0 {}",
                    block(&[
                        format!(
                            "let {value}: {item_ty} = match (try {items}.remove({index})) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}"
                        ),
                        format!("{out} = Option<{item_ty}>.Some({value})"),
                    ])
                ));
                out
            }
            "size_hint" => {
                let len = self.unique_local(format!("baSeqLen{}", e.hir_id.local_id.as_u32()));
                lines.push(format!("let {len}: u64 = {items}.len()"));
                format!("({len}, Option<u64>.Some({len}))")
            }
            "len" => format!("{items}.len()"),
            _ => unreachable!(),
        };
        Ok(Some(with_setup(lines, result)))
    }
}
