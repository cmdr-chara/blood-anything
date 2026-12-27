//! A cursor into the spare capacity of a byte vector is valid only while
//! the allocation is pinned. Prove the entire interval from reserve to
//! set_len together. Only the initialized prefix becomes visible at commit.
use super::super::{Lower, block};
use super::inherent_raw_pointer_method;
use hir::{BinOpKind, BindingMode, Expr, ExprKind as E, HirId, PatKind, StmtKind};
use rustc_ast::LitKind;
use rustc_middle::ty;
use rustc_span::sym;
use std::collections::HashMap;

#[derive(Clone, Default)]
struct Path {
    written: u64,
    lengths: HashMap<HirId, u64>,
}

struct Append<'tcx> {
    cursor: HirId,
    reserved: u64,
    writes: Vec<Write<'tcx>>,
}

struct Write<'tcx> {
    id: HirId,
    offset: Option<&'tcx Expr<'tcx>>,
    byte: &'tcx Expr<'tcx>,
}

fn integer(e: &Expr<'_>) -> Option<u64> {
    if let E::Lit(lit) = e.kind
        && let LitKind::Int(n, _) = lit.node
    {
        return n.get().try_into().ok();
    }
    None
}

impl<'tcx> Lower<'_, 'tcx> {
    fn byte_vector_call(&self, e: &Expr<'tcx>, names: &[&str]) -> Option<HirId> {
        let E::MethodCall(_, recv, ..) = e.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        let owner = self.tcx.impl_of_assoc(id)?;
        let def = self.tcx.type_of(owner).skip_binder().ty_adt_def()?;
        let ty::Adt(actual, args) = self.check.expr_ty(recv).peel_refs().kind() else {
            return None;
        };
        if self.tcx.is_diagnostic_item(sym::Vec, def.did())
            && *actual == def
            && self.program.types.global_allocator(args)
            && args.type_at(0) == self.tcx.types.u8
            && self.tcx.impl_opt_trait_ref(owner).is_none()
            && names.contains(&self.tcx.item_name(id).as_str())
        {
            self.expr_local(recv)
        } else {
            None
        }
    }

    fn raw_call(&self, e: &Expr<'tcx>, name: &str) -> bool {
        self.check
            .type_dependent_def_id(e.hir_id)
            .is_some_and(|id| inherent_raw_pointer_method(self.tcx, id, name))
    }

    // The ordinary reserve lowering retains the capacity overflow check.
    // No expression can intervene between that statement and the cursor.
    fn spare_capacity(&self, body: &hir::Block<'tcx>, vector: HirId) -> Option<u64> {
        let mut parents = self.tcx.hir_parent_iter(body.hir_id);
        let (expr, hir::Node::Expr(_)) = parents.next()? else {
            return None;
        };
        let (_, mut parent) = parents.next()?;
        if matches!(parent, hir::Node::Stmt(_)) {
            parent = parents.next()?.1;
        }
        let hir::Node::Block(outer) = parent else {
            return None;
        };
        let index = if outer.expr.is_some_and(|tail| tail.hir_id == expr) {
            outer.stmts.len()
        } else {
            outer.stmts.iter().position(|s| {
                matches!(s.kind,
                StmtKind::Expr(x) | StmtKind::Semi(x) if x.hir_id == expr)
            })?
        };
        let StmtKind::Semi(call) = outer.stmts.get(index.checked_sub(1)?)?.kind else {
            return None;
        };
        let E::MethodCall(_, _, [count], _) = call.kind else {
            return None;
        };
        if self.byte_vector_call(call, &["reserve", "reserve_exact"])? != vector {
            return None;
        }
        integer(count)
    }

    // Disallow calls, pointer escapes, overloaded operators and any access to
    // the vector. Primitive arithmetic is emitted by the regular expression
    // lowering, including its panic behavior.
    fn byte_operand(&self, e: &Expr<'tcx>) -> bool {
        if !self.check.expr_ty(e).is_integral() && !self.check.expr_ty(e).is_bool() {
            return false;
        }
        match e.kind {
            E::Lit(_) => true,
            E::Path(_) => self.expr_local(e).is_some(),
            E::Cast(inner, _) | E::DropTemps(inner) => self.byte_operand(inner),
            E::Binary(_, left, right) => {
                self.check.type_dependent_def_id(e.hir_id).is_none()
                    && self.byte_operand(left)
                    && self.byte_operand(right)
            }
            _ => false,
        }
    }

    // Prove offset calculations effect-free and in range.
    fn spare_offset(&self, e: &Expr<'tcx>, path: &Path) -> Option<u64> {
        if !self.check.expr_ty(e).is_usize() {
            return None;
        }
        match e.kind {
            E::Path(_) => path.lengths.get(&self.expr_local(e)?).copied(),
            E::Binary(op, left, right) if op.node == BinOpKind::Sub => self
                .spare_offset(left, path)?
                .checked_sub(self.spare_offset(right, path)?),
            _ => integer(e),
        }
    }

    // Track the correlation between a branch's result and the number of
    // bytes it wrote. A join that only retained a min/max would admit holes.
    fn spare_paths(
        &self,
        append: &mut Append<'tcx>,
        e: &'tcx Expr<'tcx>,
        mut paths: Vec<Path>,
        result: Option<HirId>,
    ) -> Option<Vec<Path>> {
        match e.kind {
            E::Block(body, None) => {
                for stmt in body.stmts {
                    let (StmtKind::Semi(x) | StmtKind::Expr(x)) = stmt.kind else {
                        return None;
                    };
                    paths = self.spare_paths(append, x, paths, None)?;
                }
                if let Some(tail) = body.expr {
                    return self.spare_paths(append, tail, paths, result);
                }
                result.is_none().then_some(paths)
            }
            E::Match(input, arms, hir::MatchSource::Normal) if self.byte_operand(input) => {
                let mut joined = Vec::new();
                for arm in arms {
                    if arm.guard.is_some() {
                        return None;
                    }
                    joined.extend(self.spare_paths(append, arm.body, paths.clone(), result)?);
                    if joined.len() > 64 {
                        return None;
                    }
                }
                Some(joined)
            }
            E::Call(fun, [message])
                if matches!(fun.kind, E::Path(_))
                    && matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                    if self.tcx.is_lang_item(*id, crate::LangItem::Panic))
                    && matches!(message.kind, E::Lit(_)) =>
            {
                Some(Vec::new())
            }
            E::MethodCall(_, ptr, [byte], _) if result.is_none() && self.raw_call(e, "write") => {
                if !self.byte_operand(byte) {
                    return None;
                }
                let (base, offset) = match ptr.kind {
                    E::MethodCall(_, base, [index], _) if self.raw_call(ptr, "add") => {
                        (base, Some(index))
                    }
                    _ => (ptr, None),
                };
                if self.expr_local(base)? != append.cursor {
                    return None;
                }
                for path in &mut paths {
                    let at = match offset {
                        Some(index) => self.spare_offset(index, path)?,
                        None => 0,
                    };
                    if at != path.written || at >= append.reserved {
                        return None;
                    }
                    path.written += 1;
                }
                append.writes.push(Write {
                    id: e.hir_id,
                    offset,
                    byte,
                });
                Some(paths)
            }
            _ => {
                let key = result?;
                for path in &mut paths {
                    let length = self.spare_offset(e, path)?;
                    path.lengths.insert(key, length);
                }
                Some(paths)
            }
        }
    }

    pub(in crate::lower) fn spare_byte_block(
        &mut self,
        body: &'tcx hir::Block<'tcx>,
    ) -> Result<Option<String>, String> {
        let [first, middle @ .., last] = body.stmts else {
            return Ok(None);
        };
        let StmtKind::Let(local) = first.kind else {
            return Ok(None);
        };
        let Some(init) = local.init else {
            return Ok(None);
        };
        let E::MethodCall(_, base, [start], _) = init.kind else {
            return Ok(None);
        };
        if !self.raw_u8(init, hir::Mutability::Mut) || !self.raw_call(init, "add") {
            return Ok(None);
        }
        let Some(vector) = self.byte_vector_call(base, &["as_mut_ptr"]) else {
            return Ok(None);
        };
        let PatKind::Binding(BindingMode::NONE, cursor, _, None) = local.pat.kind else {
            return Err("mutable spare cursor".into());
        };
        if local.els.is_some()
            || self.check.pat_ty(local.pat) != self.check.expr_ty(init)
            || body.expr.is_some()
            || self.byte_vector_call(start, &["len"]) != Some(vector)
        {
            return Err("spare cursor origin".into());
        }
        let reserved = self
            .spare_capacity(body, vector)
            .ok_or("unproven spare capacity")?;
        let mut append = Append {
            cursor,
            reserved,
            writes: Vec::new(),
        };
        let mut paths = vec![Path::default()];
        let mut steps = Vec::new();
        for stmt in middle {
            let (result, value) = match stmt.kind {
                StmtKind::Let(binding)
                    if binding.els.is_none()
                        && let PatKind::Binding(BindingMode::NONE, id, _, None) =
                            binding.pat.kind
                        && let Some(value) = binding.init
                        && self.check.pat_ty(binding.pat).is_usize() =>
                {
                    (Some(id), value)
                }
                StmtKind::Semi(value) | StmtKind::Expr(value) => (None, value),
                _ => return Err("spare cursor statement".into()),
            };
            paths = self
                .spare_paths(&mut append, value, paths, result)
                .filter(|paths| !paths.is_empty())
                .ok_or("unproven spare byte writes")?;
            steps.push((result, value));
        }
        let StmtKind::Semi(commit) = last.kind else {
            return Err("missing vector commit".into());
        };
        let E::MethodCall(_, receiver, [length], _) = commit.kind else {
            return Err("missing set_len".into());
        };
        let E::Binary(op, old, count) = length.kind else {
            return Err("unknown vector length".into());
        };
        if self.byte_vector_call(commit, &["set_len"]) != Some(vector)
            || op.node != BinOpKind::Add
            || self.byte_vector_call(old, &["len"]) != Some(vector)
            || paths
                .iter()
                .any(|p| self.spare_offset(count, p) != Some(p.written))
        {
            return Err("unproven initialized length".into());
        }

        self.emit_spare_append(append, steps, receiver, count)
            .map(Some)
    }

    fn emit_spare_append(
        &mut self,
        append: Append<'tcx>,
        steps: Vec<(Option<HirId>, &'tcx Expr<'tcx>)>,
        receiver: &'tcx Expr<'tcx>,
        count: &'tcx Expr<'tcx>,
    ) -> Result<String, String> {
        // The cursor never loops. Count each write site once, including
        // paths ending in panic, and bound the staging array's stack use.
        let size = append.reserved.min(append.writes.len() as u64);
        if !(1..=64).contains(&size) {
            return Err("unsupported spare byte count".into());
        }
        let mut lines = Vec::new();
        let place = self
            .exclusive_place(receiver, &mut lines)?
            .ok_or("spare vector place")?;
        let suffix = append.cursor.local_id.as_u32();
        let temp = self.unique_local(format!("baPending{suffix}"));
        let at = self.unique_local(format!("baAppendAt{suffix}"));
        lines.push(format!("let {temp}: [u8; {size}] = [0u8; {size}]"));
        // Keep writes private until set_len. Even a panic in the final byte
        // must leave the destination length and original contents unchanged.
        let mut substitutions = self.expr_substitutions.clone();
        for write in append.writes {
            let index = match write.offset {
                Some(index) => self.slice_bound(index)?,
                None => "0".into(),
            };
            substitutions.insert(
                write.id,
                format!("{temp}[{index}] = {}", self.expr(write.byte)?),
            );
        }
        let saved = std::mem::replace(&mut self.expr_substitutions, substitutions);
        let emitted = steps.into_iter().try_for_each(|(key, value)| {
            let code = self.expr(value)?;
            lines.push(match key {
                Some(key) => format!("let {}: u64 = {code}", self.local_name(key)),
                None => code,
            });
            Ok::<_, String>(())
        });
        self.expr_substitutions = saved;
        emitted?;
        let amount = self.unique_local(format!("baAppendLen{suffix}"));
        lines.push(format!("let {amount}: u64 = {}", self.expr(count)?));
        lines.push(format!("let {at}: u64 = 0"));
        lines.push(format!(
            "while {at} < {amount} {{ {place}.push({temp}[{at}]); {at} = {at} + 1 }}"
        ));
        lines.push("()".into());
        Ok(block(&lines))
    }
}
