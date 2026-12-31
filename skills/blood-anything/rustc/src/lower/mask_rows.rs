//! Fuse a row-grouped offset mask with zipped, shifted image rows. Only
//! adjacent equal keys form a group. Keep the original callback order
//! (group, row, horizontal offset, column) even for a noncommutative fold.
use super::*;
use crate::program::strip_trivial_hir;
use hir::HirId;

type Node<'tcx> = &'tcx Expr<'tcx>;

struct Rows<'tcx> {
    points: Node<'tcx>,
    vertical: String,
    horizontal: String,
    input: Node<'tcx>,
    output: Node<'tcx>,
    op: Node<'tcx>,
}

pub(super) fn name(p: &Pat<'_>) -> Option<HirId> {
    let PatKind::Binding(hir::BindingMode::NONE, id, _, None) = p.kind else {
        return None;
    };
    Some(id)
}

pub(super) fn pair<'tcx>(p: &Pat<'tcx>) -> Option<(&'tcx Pat<'tcx>, &'tcx Pat<'tcx>)> {
    let PatKind::Tuple([a, b], dots) = p.kind else {
        return None;
    };
    dots.as_opt_usize().is_none().then_some((a, b))
}

pub(super) fn binding<'tcx>(s: &hir::Stmt<'tcx>) -> Option<(HirId, Node<'tcx>)> {
    let StmtKind::Let(v) = s.kind else {
        return None;
    };
    if v.els.is_some() {
        return None;
    }
    Some((name(v.pat)?, v.init?))
}

pub(super) fn body<'tcx>(e: Node<'tcx>) -> Option<(&'tcx [hir::Stmt<'tcx>], Node<'tcx>)> {
    let E::Block(b, None) = e.kind else {
        return None;
    };
    if let Some(tail) = b.expr {
        return Some((b.stmts, tail));
    }
    let (last, stmts) = b.stmts.split_last()?;
    let (StmtKind::Semi(tail) | StmtKind::Expr(tail)) = last.kind else {
        return None;
    };
    Some((stmts, tail))
}

pub(super) fn loop_parts<'tcx>(e: Node<'tcx>) -> Option<(Node<'tcx>, &'tcx Pat<'tcx>, Node<'tcx>)> {
    let E::Match(head, [outer], MatchSource::ForLoopDesugar) = strip_trivial_hir(e).kind else {
        return None;
    };
    let E::Call(_, [source]) = head.kind else {
        return None;
    };
    let E::Loop(b, None, LoopSource::ForLoop, _) = outer.body.kind else {
        return None;
    };
    let (_, some) = Lower::for_loop_step(b).ok()?;
    let PatKind::Struct(_, [field], _) = some.pat.kind else {
        return None;
    };
    Some((source, field.pat, some.body))
}

impl<'tcx> Lower<'_, 'tcx> {
    fn mask_iter(&self, e: Node<'tcx>, method: &str) -> Option<(Node<'tcx>, Node<'tcx>)> {
        let E::MethodCall(_, recv, [arg], _) = e.kind else {
            return None;
        };
        self.iterator_method(e, method).then_some((recv, arg))
    }

    fn mask_slice(&self, e: Node<'tcx>, method: &str) -> Option<Node<'tcx>> {
        let E::MethodCall(_, recv, [], _) = e.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        self.inherent_slice_method(id, &[method]).then_some(recv)
    }

    fn mask_axis(&self, closure: Node<'tcx>) -> Option<String> {
        let E::Closure(c) = closure.kind else {
            return None;
        };
        let b = self.tcx.hir_body(c.body);
        let [point] = b.params else { return None };
        let E::Field(base, f) = b.value.kind else {
            return None;
        };
        if self.expr_local(base)? != name(point.pat)?
            || self.check.expr_ty(b.value) != self.tcx.types.i16
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(base))
        {
            return None;
        }
        Some(ident(f.name))
    }

    fn mask_zip(
        &self,
        e: Node<'tcx>,
        a: HirId,
        b: HirId,
    ) -> Option<(&'tcx Pat<'tcx>, &'tcx Pat<'tcx>, Node<'tcx>)> {
        let (zip, pat, block) = loop_parts(e)?;
        let (left, right) = self.mask_iter(zip, "zip")?;
        let (x, y) = pair(pat)?;
        (self.expr_local(left)? == a && self.expr_local(right)? == b).then_some((x, y, block))
    }

    // A skip applied to a signed coordinate discards negative values
    // through TryInto<usize>. The output side negates the offset first.
    fn mask_skip(&self, e: Node<'tcx>, axis: HirId, reverse: bool) -> Option<Node<'tcx>> {
        let (iter, arg) = self.mask_iter(e, "skip")?;
        let E::MethodCall(_, conv, [zero], _) = arg.kind else {
            return None;
        };
        let E::MethodCall(_, v, [], _) = conv.kind else {
            return None;
        };
        let unwrap = self.check.type_dependent_def_id(arg.hir_id)?;
        let cast = self.check.type_dependent_def_id(conv.hir_id)?;
        if self.tcx.item_name(unwrap).as_str() != "unwrap_or"
            || self.tcx.trait_of_assoc(unwrap).is_some()
            || !matches!(self.tcx.crate_name(unwrap.krate).as_str(), "core" | "std")
            || self.tcx.item_name(cast).as_str() != "try_into"
            || !self
                .tcx
                .is_diagnostic_item(sym::TryInto, self.tcx.trait_of_assoc(cast)?)
            || self.check.expr_ty(arg) != self.tcx.types.usize
            || !matches!(zero.kind,E::Lit(l) if matches!(l.node,LitKind::Int(n,_) if n.get()==0))
        {
            return None;
        }
        let offset = if reverse {
            let E::Unary(UnOp::Neg, inner) = v.kind else {
                return None;
            };
            inner
        } else {
            v
        };
        (self.expr_local(offset)? == axis).then_some(iter)
    }

    fn mask_buffer(&self, e: Node<'tcx>, mutable: bool) -> Option<(Node<'tcx>, HirId)> {
        let E::MethodCall(_, buffer, [len], _) = e.kind else {
            return None;
        };
        let E::Cast(width, _) = len.kind else {
            return None;
        };
        let E::MethodCall(_, image, [], _) = width.kind else {
            return None;
        };
        let chunks = self.check.type_dependent_def_id(e.hir_id)?;
        let method = self.check.type_dependent_def_id(width.hir_id)?;
        let ty = self.check.expr_ty(buffer).peel_refs();
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        let id = def.did();
        if !self.inherent_slice_method(chunks, &[if mutable { "chunks_mut" } else { "chunks" }])
            || id.is_local()
            || self.tcx.crate_name(id.krate).as_str() != "image"
            || self.tcx.item_name(id).as_str() != "ImageBuffer"
            || args.len() != 2
            || self.program.types.vec_element(args.type_at(1)) != Some(self.tcx.types.u8)
            || self.program.types.is_partial_view(ty)
            || self.check.expr_ty(image).peel_refs() != ty
            || self.tcx.trait_of_assoc(method).is_some()
            || method.krate != id.krate
            || self.tcx.item_name(method).as_str() != "width"
            || !verified_definition(
                self.tcx,
                id,
                "BA_VERIFIED_IMAGE_BUFFER",
                "md5=5b3739d2524555e3f1866b44aa21d234",
                "sha256=7d6e7ce7adf420019321c2289ff9333f8c9a814c43a45e61eb501b39a700d341",
            )
        {
            return None;
        }
        if self.check.expr_ty(buffer).is_ref() && (!self.fixed_local(buffer) || mutable)
            || self.deref_vec_field(ty, mutable)?.as_str() != "data"
        {
            return None;
        }
        self.expr_local(buffer)?;
        Some((buffer, self.expr_local(image)?))
    }

    fn mask_rows(
        &self,
        source: Node<'tcx>,
        pat: &Pat<'tcx>,
        block: Node<'tcx>,
    ) -> Option<Rows<'tcx>> {
        let tcx = self.tcx;
        let (groups, map) = self.mask_iter(source, "map")?;
        let E::MethodCall(_, chunk, [], _) = groups.kind else {
            return None;
        };
        let E::MethodCall(_, iter, [key], _) = chunk.kind else {
            return None;
        };
        let into_iter = self.check.type_dependent_def_id(groups.hir_id)?;
        let method = self.check.type_dependent_def_id(chunk.hir_id)?;
        if !tcx.is_lang_item(into_iter, crate::LangItem::IntoIterIntoIter)
            || method.is_local()
            || tcx.crate_name(method.krate).as_str() != "itertools"
            || tcx.def_path_str(method) != "itertools::Itertools::chunk_by"
            || !verified_definition(
                tcx,
                method,
                "BA_VERIFIED_ITERTOOLS",
                "md5=8b9d29de514190ccde0f261767bb5fd2",
                "sha256=cac2e34f5b83156078fbbb0137e173c1b4aa63528259f82100e16d7501692ee8",
            )
        {
            return None;
        }
        let points = self.mask_slice(iter, "iter")?;
        let E::Field(root, _) = points.kind else {
            return None;
        };
        self.expr_local(root)?;
        let point = self.program.types.vec_element(self.check.expr_ty(points))?;
        if !point.ty_adt_def()?.is_struct()
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(root))
        {
            return None;
        }
        let E::Closure(c) = map.kind else { return None };
        let mapped = tcx.hir_body(c.body);
        let [p] = mapped.params else { return None };
        let (y0, line0) = pair(p.pat)?;
        let E::Tup([y1, line1]) = mapped.value.kind else {
            return None;
        };
        let (group, coord) = self.mask_iter(line1, "map")?;
        if self.expr_local(y1)? != name(y0)? || self.expr_local(group)? != name(line0)? {
            return None;
        }
        let vertical = self.mask_axis(key)?;
        let horizontal = self.mask_axis(coord)?;
        let (y, line_group) = pair(pat)?;
        let ([ys, ls, ins, outs], row_loop) = body(block)? else {
            return None;
        };
        let (row, converted) = binding(ys)?;
        let E::Call(f, [v]) = converted.kind else {
            return None;
        };
        let ty::FnDef(from, _) = *self.check.expr_ty(f).kind() else {
            return None;
        };
        let (line, collected) = binding(ls)?;
        let E::MethodCall(_, g, [], _) = collected.kind else {
            return None;
        };
        if !matches!(f.kind, E::Path(_))
            || !tcx.is_diagnostic_item(sym::From, tcx.trait_of_assoc(from)?)
            || self.check.expr_ty(converted) != tcx.types.i64
            || self.expr_local(v)? != name(y)?
            || !self.iterator_method(collected, "collect")
            || self.expr_local(g)? != name(line_group)?
            || self
                .program
                .types
                .vec_element(self.check.expr_ty(collected))
                != Some(tcx.types.i16)
        {
            return None;
        }
        let (inputs, i) = binding(ins)?;
        let (outputs, o) = binding(outs)?;
        let (input, a) = self.mask_buffer(self.mask_skip(i, row, false)?, false)?;
        let (output, b) = self.mask_buffer(self.mask_skip(o, row, true)?, true)?;
        if a != b || a != self.expr_local(input)? || a == self.expr_local(output)? {
            return None;
        }
        let (src, dst, row_body) = self.mask_zip(row_loop, inputs, outputs)?;
        let ([], x_loop) = body(row_body)? else {
            return None;
        };
        let (offsets, x, x_body) = loop_parts(x_loop)?;
        let E::MethodCall(_, xs, [], _) = offsets.kind else {
            return None;
        };
        if !self.iterator_method(offsets, "copied")
            || self.expr_local(self.mask_slice(xs, "iter")?)? != line
        {
            return None;
        }
        let ([items, targets], pixel_loop) = body(x_body)? else {
            return None;
        };
        let (items, i) = binding(items)?;
        let (targets, o) = binding(targets)?;
        if self.expr_local(self.mask_slice(self.mask_skip(i, name(x)?, false)?, "iter")?)?
            != name(src)?
            || self.expr_local(self.mask_slice(self.mask_skip(o, name(x)?, true)?, "iter_mut")?)?
                != name(dst)?
        {
            return None;
        }
        let (read, write, inner) = self.mask_zip(pixel_loop, items, targets)?;
        let PatKind::Ref(read, ..) = read.kind else {
            return None;
        };
        let ([], assign) = body(inner)? else {
            return None;
        };
        let E::Assign(place, call, _) = assign.kind else {
            return None;
        };
        let E::Call(op, [pixel, old]) = call.kind else {
            return None;
        };
        let ty::Param(p) = *self.check.expr_ty(op).kind() else {
            return None;
        };
        if !self.program.functions[&self.key]
            .callables
            .contains_key(&p.index)
            || self.expr_local(pixel)? != name(read)?
        {
            return None;
        }
        self.expr_local(op)?;
        for e in [place, old] {
            let E::Unary(UnOp::Deref, local) = e.kind else {
                return None;
            };
            if self.expr_local(local)? != name(write)? {
                return None;
            }
        }
        Some(Rows {
            points,
            vertical,
            horizontal,
            input,
            output,
            op,
        })
    }

    pub(super) fn grouped_row_updates(
        &mut self,
        source: Node<'tcx>,
        pat: &Pat<'tcx>,
        block: Node<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(Rows {
            points,
            vertical,
            horizontal,
            input,
            output,
            op,
        }) = self.mask_rows(source, pat, block)
        else {
            return Ok(None);
        };
        let points = self.expr(points)?;
        let (E::Path(ref src), E::Path(ref dst)) = (input.kind, output.kind) else {
            return Ok(None);
        };
        let image = self.path(input, src)?;
        let result = self.path(output, dst)?;
        let op = self.expr(op)?;
        let mut prefix = format!("baMask{}", source.hir_id.local_id.as_u32());
        while [
            "Start", "Y", "End", "W", "I", "O", "At", "X", "A", "B", "Index",
        ]
        .iter()
        .any(|suffix| {
            let var = format!("{prefix}{suffix}");
            self.unique_local(var.clone()) != var
        }) {
            prefix.push('_');
        }
        let checked = if self.tcx.sess.overflow_checks() {
            format!("assert {prefix}X != -32768i64")
        } else {
            String::new()
        };
        // Deref for ImageBuffer is the whole data slice, including any
        // partial row past the image dimensions. Never wrap into another row.
        Ok(Some(format!("{{
    let {prefix}Start = 0u64
    while {prefix}Start < {points}.len() {{
        let {prefix}Y = {points}[{prefix}Start].{vertical}.to_i64()
        let {prefix}End = {prefix}Start + 1u64
        while {prefix}End < {points}.len() && {points}[{prefix}End].{vertical}.to_i64() == {prefix}Y {{
            {prefix}End += 1
        }}
        let {prefix}W = {image}.width.to_u64()
        assert {prefix}W != 0
        let {prefix}I = if {prefix}Y > 0 {{ {prefix}Y.to_u64() * {prefix}W }} else {{ 0u64 }}
        let {prefix}O = if {prefix}Y < 0 {{ (-{prefix}Y).to_u64() * {prefix}W }} else {{ 0u64 }}
        while {prefix}I < {image}.data.len() && {prefix}O < {result}.data.len() {{
            let {prefix}At = {prefix}Start
            while {prefix}At < {prefix}End {{
                let {prefix}X = {points}[{prefix}At].{horizontal}.to_i64()
                {checked}
                let {prefix}A = if {prefix}X > 0 {{ {prefix}X.to_u64() }} else {{ 0u64 }}
                let {prefix}B = if {prefix}X < 0 && {prefix}X != -32768i64 {{ (-{prefix}X).to_u64() }} else {{ 0u64 }}
                while {prefix}A < {prefix}W && {prefix}B < {prefix}W && {prefix}I + {prefix}A < {image}.data.len() && {prefix}O + {prefix}B < {result}.data.len() {{
                    let {prefix}Index = {prefix}O + {prefix}B
                    {result}.data[{prefix}Index] = {op}({image}.data[{prefix}I + {prefix}A], {result}.data[{prefix}Index])
                    {prefix}A += 1
                    {prefix}B += 1
                }}
                {prefix}At += 1
            }}
            {prefix}I += {prefix}W
            {prefix}O += {prefix}W
        }}
        {prefix}Start = {prefix}End
    }}
}}")))
    }
}
