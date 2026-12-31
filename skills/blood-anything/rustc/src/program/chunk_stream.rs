//! Fuse a fixed number of copied slice iterators with a write into complete
//! output groups. Each iterator is polled once per group. Exhausted inputs
//! leave their slot unchanged, including when a partial input chunk remains.
use super::*;
use entry_fold::by_value;
use hir::{ExprKind as E, HirId, Mutability, StmtKind as S};
use rustc_ast::LitKind;

type Node<'tcx> = &'tcx Expr<'tcx>;

struct Proof<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
}

fn split<'tcx>(e: Node<'tcx>) -> Option<(&'tcx [hir::Stmt<'tcx>], Node<'tcx>)> {
    let E::Block(b, None) = e.kind else {
        return None;
    };
    if let Some(tail) = b.expr {
        return Some((b.stmts, tail));
    }
    let (last, stmts) = b.stmts.split_last()?;
    let (S::Expr(tail) | S::Semi(tail)) = last.kind else {
        return None;
    };
    Some((stmts, tail))
}

fn binding<'tcx>(s: &hir::Stmt<'tcx>) -> Option<(HirId, Node<'tcx>)> {
    let S::Let(v) = s.kind else { return None };
    if v.els.is_some() {
        return None;
    }
    Some((by_value(v.pat)?, v.init?))
}

fn iteration<'tcx>(e: Node<'tcx>) -> Option<(Node<'tcx>, HirId, Node<'tcx>)> {
    let E::Match(head, [arm], hir::MatchSource::ForLoopDesugar) = strip_trivial_hir(e).kind else {
        return None;
    };
    let E::Call(_, [source]) = head.kind else {
        return None;
    };
    let E::Loop(b, None, hir::LoopSource::ForLoop, _) = arm.body.kind else {
        return None;
    };
    let (_, some) = Lower::for_loop_step(b).ok()?;
    let PatKind::Struct(_, [field], _) = some.pat.kind else {
        return None;
    };
    Some((source, by_value(field.pat)?, some.body))
}

impl<'tcx> Proof<'_, 'tcx> {
    fn local(&self, expr: Node<'tcx>) -> Option<HirId> {
        builtin_reborrow(self.check.expr_adjustments(expr))
            .then_some(loan_path_local(self.check, expr)?)
    }

    fn closure(&self, expr: Node<'tcx>) -> Option<(HirId, Node<'tcx>)> {
        let E::Closure(c) = expr.kind else {
            return None;
        };
        let b = self.tcx.hir_body(c.body);
        let [p] = b.params else { return None };
        Some((by_value(p.pat)?, strip_trivial_hir(b.value)))
    }

    fn core(&self, expr: Node<'tcx>, name: &str) -> Option<DefId> {
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        (self.tcx.crate_name(id.krate).as_str() == "core"
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.item_name(id).as_str() == name)
            .then_some(id)
    }

    fn array_method(&self, expr: Node<'tcx>, name: &str) -> Option<()> {
        let id = self.core(expr, name)?;
        self.tcx
            .type_of(self.tcx.impl_of_assoc(id)?)
            .skip_binder()
            .is_array()
            .then_some(())
    }

    fn chunks(&self, expr: Node<'tcx>, method: &str) -> Option<Node<'tcx>> {
        let E::Field(call, index) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, owner, [], _) = call.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(call.hir_id)?;
        (index.as_str() == "0" && inherent_slice_method(self.tcx, id, &[method])).then_some(owner)
    }

    fn copied(&self, expr: Node<'tcx>) -> Option<HirId> {
        let E::MethodCall(_, source, [f], _) = expr.kind else {
            return None;
        };
        self.array_method(expr, "map")?;
        let (param, copied) = self.closure(f)?;
        let E::MethodCall(_, iter, [], _) = copied.kind else {
            return None;
        };
        let E::MethodCall(_, data, [], _) = iter.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(copied.hir_id)?;
        if self.tcx.item_name(method).as_str() != "copied"
            || self.tcx.trait_of_assoc(method)? != self.tcx.lang_items().iterator_trait()?
            || !inherent_slice_method(
                self.tcx,
                self.check.type_dependent_def_id(iter.hir_id)?,
                &["iter"],
            )
            || self.local(data)? != param
        {
            return None;
        }
        self.local(source)
    }

    fn next(&self, expr: Node<'tcx>) -> Option<HirId> {
        let E::MethodCall(_, each, [callback], _) = expr.kind else {
            return None;
        };
        let E::MethodCall(_, streams, [], _) = each.kind else {
            return None;
        };
        self.array_method(expr, "map")?;
        self.array_method(each, "each_mut")?;
        let ty::FnDef(id, _) = *self.check.expr_ty(callback).kind() else {
            return None;
        };
        if !matches!(callback.kind, E::Path(_))
            || self.tcx.trait_of_assoc(id)? != self.tcx.lang_items().iterator_trait()?
            || self.tcx.item_name(id).as_str() != "next"
        {
            return None;
        }
        self.local(streams)
    }

    fn indices(&self, range: Node<'tcx>, count: ty::Const<'tcx>) -> Option<()> {
        let E::Struct(_, [first, last], hir::StructTailExpr::None) = range.kind else {
            return None;
        };
        if !self.tcx.is_lang_item(
            self.check.expr_ty(range).ty_adt_def()?.did(),
            crate::LangItem::Range,
        ) || first.ident.as_str() != "start"
            || last.ident.as_str() != "end"
            || !matches!(first.expr.kind, E::Lit(l) if matches!(l.node, LitKind::Int(n, _) if n.get() == 0))
        {
            return None;
        }
        match (count.kind(), last.expr.kind) {
            (ty::ConstKind::Param(p), E::Path(ref path)) => {
                let owner = range.hir_id.owner.def_id;
                let id = self.tcx.generics_of(owner).const_param(p, self.tcx).def_id;
                (self.check.qpath_res(path, last.expr.hir_id) == Res::Def(DefKind::ConstParam, id))
                    .then_some(())
            }
            (_, E::Lit(l)) if matches!(l.node, LitKind::Int(n, _) if n.get() == u128::from(array_len(self.tcx, count)?)) => {
                Some(())
            }
            _ => None,
        }
    }

    fn body(&self, body: &'tcx hir::Body<'tcx>) -> Option<()> {
        let [dst, src] = body.params else { return None };
        let ty::Array(_, count) = *self.check.pat_ty(src.pat).kind() else {
            return None;
        };
        let ([init], outer) = split(body.value)? else {
            return None;
        };
        let (streams, map) = binding(init)?;
        let (chunks, group, step) = iteration(outer)?;
        let base = self.chunks(chunks, "as_chunks_mut")?;
        let ty::Slice(chunk) = *self.check.expr_ty(chunks).peel_refs().kind() else {
            return None;
        };
        let ty::Array(_, width) = *chunk.kind() else {
            return None;
        };
        let ([pull], inner) = split(step)? else {
            return None;
        };
        let (values, next) = binding(pull)?;
        if self.local(base)? != by_value(dst.pat)?
            || self.copied(map)? != by_value(src.pat)?
            || width != count
            || self.next(next)? != streams
        {
            return None;
        }
        let (range, i, update) = iteration(inner)?;
        self.indices(range, count)?;
        let ([], assign) = split(update)? else {
            return None;
        };
        let E::Assign(place, value, _) = assign.kind else {
            return None;
        };
        let E::MethodCall(_, option, [fallback], _) = value.kind else {
            return None;
        };
        self.core(value, "unwrap_or")?;
        let indexed = |e: Node<'tcx>| {
            let E::Index(base, index, _) = e.kind else {
                return None;
            };
            (self.local(index)? == i).then_some(self.local(base)?)
        };
        (indexed(place)? == group && indexed(option)? == values && indexed(fallback)? == group)
            .then_some(())
    }
}

fn extent<'tcx>(tcx: TyCtxt<'tcx>, n: ty::Const<'tcx>) -> Option<String> {
    if let ty::ConstKind::Param(p) = n.kind() {
        return Some(format!(
            "BaConst_usize.value<{}>()",
            type_param_name(p.name, p.index)
        ));
    }
    Some(format!("{}u64", array_len(tcx, n)?))
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
    f: &mut Function<'tcx>,
) -> Option<String> {
    let [dst, src] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, dst, Mutability::Mut) = *dst.kind() else {
        return None;
    };
    let ty::Slice(item) = *dst.kind() else {
        return None;
    };
    let ty::Array(element, size) = *item.kind() else {
        return None;
    };
    let ty::Array(input, count) = *src.kind() else {
        return None;
    };
    let ty::Ref(_, input, Mutability::Not) = *input.kind() else {
        return None;
    };
    let tcx = types.tcx;
    if input != dst
        || !element.is_primitive()
        || wide_int(element)
        || !sig.output().is_unit()
        || sig.safety().is_unsafe()
        || tcx.def_kind(key.id) != DefKind::Fn
        || key.array_views != 0
    {
        return None;
    }
    Proof {
        tcx,
        check: tcx.typeck_body(body.id()),
    }
    .body(body)?;
    let value = types.blood(element).ok()?;
    let count = extent(tcx, count)?;
    let size = extent(tcx, size)?;
    f.params.push(("dst".into(), format!("[{value}]")));
    f.params.push(("src".into(), format!("[[{value}]]")));
    f.effects.mutable.insert(0);
    f.erased_borrows = true;
    f.output = "()".into();
    // Divide before multiplying. Even a very large width with no complete
    // groups must leave the output alone without overflowing an index.
    Some(format!(
        "{{
    let count: u64 = {count}
    let width: u64 = {size}
    assert width > 0
    assert src.len() == count
    assert count > 0
    for row in 0u64..(dst.len() / width / count) {{
        for column in 0u64..count {{
            if row < src[column].len() / width {{
                for offset in 0u64..width {{
                    dst[(row * count + column) * width + offset] = src[column][row * width + offset]
                }}
            }}
        }}
    }}
}}"
    ))
}

// Only erase views constructed at this call. The typed arguments fix both
// widths. TryFrom<&[T]> for [T; C] checks exactly the length guarded above.
pub(crate) fn arguments<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    args: &[Node<'tcx>],
) -> Option<[Node<'tcx>; 2]> {
    let [chunks, map] = *args else { return None };
    let proof = Proof { tcx, check };
    let dst = proof.chunks(chunks, "as_chunks_mut")?;
    let E::MethodCall(_, array, [callback], _) = map.kind else {
        return None;
    };
    proof.array_method(map, "map")?;
    let (param, view) = proof.closure(callback)?;
    if proof.local(proof.chunks(view, "as_chunks")?)? != param {
        return None;
    }
    let E::MethodCall(_, conversion, [], _) = array.kind else {
        return None;
    };
    proof.core(array, "unwrap")?;
    let E::Call(fun, [src]) = conversion.kind else {
        return None;
    };
    let ty::FnDef(method, _) = *check.expr_ty(fun).kind() else {
        return None;
    };
    let ty::Ref(_, output, Mutability::Mut) = *check.expr_ty(dst).kind() else {
        return None;
    };
    let ty::Ref(_, inputs, Mutability::Not) = *check.expr_ty(src).kind() else {
        return None;
    };
    let ty::Slice(input) = *inputs.kind() else {
        return None;
    };
    let ty::Ref(_, input, Mutability::Not) = *input.kind() else {
        return None;
    };
    if !matches!(fun.kind, E::Path(_))
        || !output.is_slice()
        || input != output
        || !tcx.is_diagnostic_item(rustc_span::sym::TryFrom, tcx.trait_of_assoc(method)?)
        || tcx.item_name(method).as_str() != "try_from"
        || !check.expr_ty(array).is_array()
    {
        return None;
    }
    proof.local(dst)?;
    proof.local(src)?;
    Some([dst, src])
}
