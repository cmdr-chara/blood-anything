use super::*;
use rustc_span::sym;

use hir::intravisit::Visitor;

#[derive(Clone, Copy)]
pub(super) enum ChunkWidth<'tcx> {
    Const(DefId),
    Runtime(&'tcx Expr<'tcx>),
}

type FoldState<'tcx> = Vec<(String, String, Ty<'tcx>)>;
type ChunkLeaf<'tcx> = (
    &'tcx Expr<'tcx>,
    &'tcx Pat<'tcx>,
    Option<(&'tcx Expr<'tcx>, ChunkWidth<'tcx>, Option<hir::HirId>)>,
);

enum TextCallback {
    Trim,
    Copy,
    Len,
    IsEmpty,
}

// Blood takes one implementation of a trait per type, so the witness cannot
// name the accumulator. A fold is generic in it and can only choose which items
// to pass and in which order: the cursor replays exactly that sequence.
pub(super) const FOLD_WITNESS: &str = "pub struct BaFoldCursor<I, A> { source: Vec<I>, items: Vec<A> }

pub trait BaIteratorFold<A> {
    fn begin(move iter: Self) -> BaFoldCursor<Self, A>
    fn step(mut cursor: BaFoldCursor<Self, A>) -> Option<A>
}

pub fn baIteratorFold<A, I: BaIteratorFold<A>, B>(move iter: I, move init: B, f: (move B, move A) -> B) -> B {
    let cursor: BaFoldCursor<I, A> = BaIteratorFold.begin<I>(move iter)
    let acc = init
    while true {
        match BaIteratorFold.step<I>(mut cursor) {
            .Some(item) => { acc = f(move acc, move item) },
            .None => break,
        }
    }
    acc
}";

impl<'tcx> Lower<'_, 'tcx> {
    // Resolve the inherent slice API once for both HIR pipelines and
    // MIR cursor construction. A similarly named trait method cannot match.
    pub(super) fn overlapping_slice_groups(&self, method: DefId) -> bool {
        self.inherent_slice_method(method, &["windows"])
    }

    pub(super) fn window_count(len: &str, size: &str) -> String {
        format!("if {size} > {len} {{ 0 }} else {{ ({len} - {size}) + 1 }}")
    }

    // A one-level nonlocal break out of a for loop can be represented with a
    // flag when the inner loop is the whole outer body: after the inner loop
    // there is no user code whose execution would depend on the missing jump.
    // The scanner still requires the labeled break to be exactly one loop
    // deep; deeper propagation is a different control-flow problem.
    fn sole_loop_labeled_breaks(&self, body: &'tcx Expr<'tcx>, target: hir::HirId) -> bool {
        struct Scan {
            target: hir::HirId,
            depth: usize,
            valid: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::Loop(..) = e.kind {
                    self.depth += 1;
                    intravisit::walk_expr(self, e);
                    self.depth -= 1;
                    return;
                }
                if let E::Break(dest, _) = e.kind
                    && dest.label.is_some()
                    && dest.target_id.is_ok_and(|id| id == self.target)
                    && self.depth != 1
                {
                    self.valid = false;
                }
                intravisit::walk_expr(self, e);
            }
        }
        fn loop_expression(e: &Expr<'_>) -> bool {
            matches!(e.kind, E::Loop(..) | E::Match(_, _, MatchSource::ForLoopDesugar))
        }
        fn strip<'a>(mut e: &'a Expr<'a>) -> &'a Expr<'a> {
            while let E::DropTemps(inner) | E::Use(inner, _) = e.kind {
                e = inner;
            }
            e
        }
        fn tail_loop(e: &Expr<'_>) -> bool {
            let e = strip(e);
            if loop_expression(e) {
                return true;
            }
            let E::Block(block, None) = e.kind else {
                return false;
            };
            if block.stmts.is_empty()
                && let Some(tail) = block.expr
            {
                return tail_loop(tail);
            }
            if block.expr.is_none() && block.stmts.len() == 1 {
                return match block.stmts[0].kind {
                    StmtKind::Expr(e) | StmtKind::Semi(e) => tail_loop(e),
                    _ => false,
                };
            }
            let [stmt] = block.stmts else {
                return false;
            };
            let StmtKind::Let(local) = stmt.kind else {
                return false;
            };
            let Some(init) = local.init else {
                return false;
            };
            let Some(tail) = block.expr.map(strip) else {
                return false;
            };
            if !tail_loop(init) {
                return false;
            }
            let PatKind::Binding(_, key, _, None) = local.pat.kind else {
                return false;
            };
            let E::Path(hir::QPath::Resolved(_, path)) = tail.kind else {
                return false;
            };
            matches!(path.res, Res::Local(id) if id == key)
        }
        fn tail_loop_after_prefix(e: &Expr<'_>) -> bool {
            let e = strip(e);
            if loop_expression(e) {
                return true;
            }
            let E::Block(block, None) = e.kind else {
                return false;
            };
            if let Some(tail) = block.expr {
                return tail_loop_after_prefix(tail);
            }
            let Some((last, _)) = block.stmts.split_last() else {
                return false;
            };
            match last.kind {
                StmtKind::Expr(e) | StmtKind::Semi(e) => tail_loop_after_prefix(e),
                _ => false,
            }
        }
        fn loop_count(e: &Expr<'_>) -> usize {
            struct Count(usize);
            impl<'tcx> intravisit::Visitor<'tcx> for Count {
                fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                    if matches!(e.kind, E::Loop(..)) {
                        self.0 += 1;
                    }
                    intravisit::walk_expr(self, e);
                }
            }
            let mut count = Count(0);
            intravisit::Visitor::visit_expr(&mut count, e);
            count.0
        }
        // Earlier statements in the outer iteration do not affect the flag
        // encoding when the single inner loop is the tail of that iteration.
        // With several loops a non-tail loop could otherwise be mistaken for
        // the tail one, so retain the stricter shape there.
        if !tail_loop(body) && !(loop_count(body) == 1 && tail_loop_after_prefix(body)) {
            return false;
        }
        let mut scan = Scan { target, depth: 0, valid: true };
        intravisit::Visitor::visit_expr(&mut scan, body);
        scan.valid
    }

    fn owned_vec_into_iter(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let call = crate::program::strip_trivial_hir(expr);
        let E::MethodCall(_, receiver, [], _) = call.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let owner = self.tcx.trait_of_assoc(method)?;
        let ty = self.check.expr_ty(receiver);
        let ty::Adt(def, args) = ty.kind() else {
            return None;
        };
        if !self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
            || self.tcx.item_name(method).as_str() != "into_iter"
            || !self.tcx.is_diagnostic_item(sym::Vec, def.did())
            || !self.program.types.global_allocator(args)
            || self.check.expr_ty_adjusted(receiver) != ty
        {
            return None;
        }
        Some((crate::program::strip_trivial_hir(receiver), args.type_at(0)))
    }

    // Both conversions must consume the original vectors. Only the standard
    // iterator conversion may run ahead of a short-circuiting consumer.
    fn flattened_vec_element(
        &self,
        source: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Option<Ty<'tcx>> {
        let (_, row) = self.owned_vec_into_iter(source)?;
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return None;
        };
        let PatKind::Binding(_, key, _, None) = param.pat.kind else {
            return None;
        };
        let (operand, element) = self.owned_vec_into_iter(body.value)?;
        if !self.tcx.closure_captures(closure.def_id).is_empty()
            || self.check.pat_ty(param.pat) != row
            || crate::program::local_path_binding(&self.check, operand) != Some(key)
        {
            return None;
        }
        Some(element)
    }

    fn vec_callback_element(&self, callback: &'tcx Expr<'tcx>) -> Option<Ty<'tcx>> {
        let output = match *self.check.expr_ty(callback).kind() {
            ty::Closure(_, parts) => parts.as_closure().sig().skip_binder().output(),
            ty::FnDef(id, _)
                if matches!(callback.kind, E::Path(_))
                    && (id.is_local() || self.program.types.imported_functions.contains(&id)) =>
            {
                normalized_signature(self.tcx, Key::original(id)).ok()?.output()
            }
            _ => return None,
        };
        let ty::Adt(def, args) = output.kind() else {
            return None;
        };
        (self.tcx.is_diagnostic_item(sym::Vec, def.did())
            && self.program.types.global_allocator(args))
            .then(|| args.type_at(0))
    }

    // A flat_map whose callback is exactly the resolved primitive
    // to_*_bytes method is pure. Over a fixed array source the whole
    // expansion is bounded, so materializing it cannot observe the laziness
    // of the standard adapter even before a downstream take.
    fn fixed_bytes_flatmap_callback(&self, f: &'tcx Expr<'tcx>) -> Option<(Ty<'tcx>, u64, Ty<'tcx>)> {
        let E::Closure(closure) = f.kind else {
            return None;
        };
        if !self.tcx.closure_captures(closure.def_id).is_empty() {
            return None;
        }
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return None;
        };
        let PatKind::Binding(_, key, _, None) = param.pat.kind else {
            return None;
        };
        let value = crate::program::strip_trivial_hir(body.value);
        let E::MethodCall(_, receiver, [], _) = value.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(value.hir_id)?;
        if !matches!(
            self.tcx.item_name(method).as_str(),
            "to_be_bytes" | "to_le_bytes" | "to_ne_bytes"
        ) || self.tcx.trait_of_assoc(method).is_some()
        {
            return None;
        }
        let imp = self.tcx.impl_of_assoc(method)?;
        if !matches!(self.tcx.def_kind(imp), DefKind::Impl { of_trait: false }) {
            return None;
        }
        let owner = self.tcx.type_of(imp).instantiate_identity().skip_normalization();
        if !(owner.is_numeric() && !wide_int(owner)) {
            return None;
        }
        if self.check.pat_ty(param.pat).peel_refs() != owner {
            return None;
        }
        let mut operand = crate::program::strip_trivial_hir(receiver);
        while let E::Unary(UnOp::Deref, inner) = operand.kind {
            operand = crate::program::strip_trivial_hir(inner);
        }
        if crate::program::local_path_binding(&self.check, operand) != Some(key) {
            return None;
        }
        let ty::Closure(_, parts) = self.check.expr_ty(f).kind() else {
            return None;
        };
        let output = parts.as_closure().sig().skip_binder().output();
        let ty::Array(element, len) = output.kind() else {
            return None;
        };
        if *element != self.tcx.types.u8 {
            return None;
        }
        let count = crate::types::array_len(self.tcx, *len)?;
        (count <= 64).then_some((*element, count, output))
    }

    fn fixed_array_iter_len(&self, recv: &'tcx Expr<'tcx>) -> Option<u64> {
        let recv = crate::program::strip_trivial_hir(recv);
        let E::MethodCall(_, collection, [], _) = recv.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(recv.hir_id)?;
        if self.tcx.item_name(method).as_str() != "iter"
            || !self.inherent_slice_method(method, &["iter"])
        {
            return None;
        }
        let ty::Array(_, len) = self.check.expr_ty(collection).peel_refs().kind() else {
            return None;
        };
        crate::types::array_len(self.tcx, *len)
    }

    fn repeatable_clone_element(&self, element_ty: Ty<'tcx>) -> bool {
        if element_ty.is_primitive() && !wide_int(element_ty) {
            return true;
        }
        if matches!(element_ty.kind(), ty::Param(_) | ty::Alias(..)) {
            return false;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        element_ty.is_freeze(self.tcx, env)
            && self.program.types.snapshot_cloneable_data(element_ty)
            && !self.handwritten_clone(element_ty)
    }

    // Text that keeps its storage while views into it are alive. A `&str`
    // local can be pointed elsewhere during the loop; Blood stores it by value.
    fn steady_text(&self, e: &'tcx Expr<'tcx>) -> bool {
        match e.kind {
            E::Lit(_) => true,
            E::Path(_) => {
                self.place_root(e).is_some()
                    && (self.fixed_local(e) || !self.check.expr_ty(e).is_ref())
            }
            E::Field(base, _) => !self.check.expr_ty(e).is_ref() && self.steady_text(base),
            E::DropTemps(x) | E::AddrOf(_, _, x) | E::Unary(UnOp::Deref, x) => self.steady_text(x),
            E::MethodCall(_, receiver, args, _) => {
                self.check.expr_ty(e).is_ref()
                    && self.steady_text(receiver)
                    && args.iter().all(|arg| self.steady_text(arg))
            }
            _ => false,
        }
    }

    fn scan_try_desugars(
        &self,
        expr: &'tcx Expr<'tcx>,
    ) -> (Vec<Option<&'tcx Expr<'tcx>>>, bool) {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            tcx: TyCtxt<'tcx>,
            depth: usize,
            operands: Vec<Option<&'tcx Expr<'tcx>>>,
            nested: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::Match(head, _, MatchSource::TryDesugar(_)) = e.kind {
                    if self.depth == 0 {
                        self.operands.push(match head.kind {
                            E::Call(_, [operand]) => Some(operand),
                            _ => None,
                        });
                    } else {
                        self.nested = true;
                    }
                }
                let e = self.lower.iterator_initializer(e);
                if let E::Closure(closure) = e.kind {
                    self.depth += 1;
                    self.visit_expr(self.tcx.hir_body(closure.body).value);
                    self.depth -= 1;
                    return;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            lower: self,
            tcx: self.tcx,
            depth: 0,
            operands: Vec::new(),
            nested: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, expr);
        (scan.operands, scan.nested)
    }

    fn try_scan_any(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let (operands, nested) = self.scan_try_desugars(expr);
        !operands.is_empty() || nested
    }

    fn iterator_initializer(&self, mut expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
        // Each immutable binding refers only to earlier initializers.
        while let Some(key) = self.expr_local(expr)
            && let Some(&init) = self.lazy_iterators.get(&key).or_else(|| self.local_closures.get(&key))
        {
            expr = init;
        }
        expr
    }

    // A closure-local `?` may ride the enclosing function's fail channel only
    // when the fallible mapper is the outermost adapter before collect. An
    // intervening skip/filter/map can drop or rewrite the first Err, making
    // direct propagation observable. Nested closures are rejected for the
    // same reason: they can catch and translate the error locally.
    fn direct_result_try_operands(
        &self,
        recv: &'tcx Expr<'tcx>,
    ) -> Result<Vec<Option<&'tcx Expr<'tcx>>>, String> {
        let recv = self.iterator_initializer(recv);
        if let E::MethodCall(_, inner, [mapper], _) = recv.kind
            && self.iterator_method(recv, "map")
        {
            let mapper_expr = self.iterator_initializer(mapper);
            if let E::Closure(closure) = mapper_expr.kind {
                let body = self.tcx.hir_body(closure.body);
                let (direct, nested) = self.scan_try_desugars(body.value);
                if nested {
                    return Err("collect result closure propagation".into());
                }
                if !direct.is_empty() {
                    if self.try_scan_any(inner) || !self.only_plain_closure_captures(recv) {
                        return Err("collect result closure propagation".into());
                    }
                    return Ok(direct);
                }
            }
        }
        if self.try_scan_any(recv) {
            return Err("collect result closure propagation".into());
        }
        Ok(Vec::new())
    }

    fn only_plain_closure_captures(&self, expr: &'tcx Expr<'tcx>) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            bad: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                let e = self.lower.iterator_initializer(e);
                if let E::Closure(closure) = e.kind {
                    let lower = self.lower;
                    let env = ty::TypingEnv::post_analysis(lower.tcx, lower.id);
                    self.bad |= lower.tcx.closure_captures(closure.def_id).iter().any(|capture| {
                        if matches!(
                            capture.info.capture_kind,
                            ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable)
                        ) {
                            return true;
                        }
                        !lower
                            .tcx
                            .type_is_copy_modulo_regions(env, capture.place.base_ty)
                            && !lower.program.types.cloneable_data(capture.place.base_ty)
                    });
                    self.visit_expr(lower.tcx.hir_body(closure.body).value);
                    return;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan { lower: self, bad: false };
        intravisit::Visitor::visit_expr(&mut scan, expr);
        !scan.bad
    }

    fn type_contains_drop(&self, ty: Ty<'tcx>) -> bool {
        ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
            matches!(part.kind(), ty::Adt(def, _) if def.has_dtor(self.tcx))
        })
    }

    // When the collect expression itself is the operand of the enclosing
    // function's `?`, an error propagated by a closure-local `?` has exactly
    // the same externally visible control flow as producing that Err item:
    // collection stops and the enclosing function returns immediately. The
    // admitted iterator/captures carry no mutable or destructor state whose
    // drop order this shortcut could skip. This proof is needed only because
    // Blood has no closure-local early exit.
    pub(super) fn directly_propagated_result(&self, hir_id: hir::HirId) -> bool {
        let mut parents = self.tcx.hir_parent_iter(hir_id);
        let Some((_, hir::Node::Expr(branch_call))) = parents.next() else {
            return false;
        };
        let E::Call(fun, [operand]) = branch_call.kind else {
            return false;
        };
        if operand.hir_id != hir_id {
            return false;
        }
        let E::Path(ref path) = fun.kind else {
            return false;
        };
        let Res::Def(_, branch) = self.check.qpath_res(path, fun.hir_id) else {
            return false;
        };
        if !self.tcx.is_lang_item(branch, crate::LangItem::TryTraitBranch) {
            return false;
        }
        let Some((_, hir::Node::Expr(try_match))) = parents.next() else {
            return false;
        };
        matches!(try_match.kind, E::Match(head, _, MatchSource::TryDesugar(_))
            if head.hir_id == branch_call.hir_id)
    }

    // A guard such as `if cond { return value; }` at statement level is a
    // closure-local early exit. Since the rest of the closure is unreachable
    // when the guard fires, it is exactly the expression
    // `if cond { value } else { continuation }`. Only simple sequential lets
    // and a solitary return in the guard are rewritten; arbitrary control
    // flow still stays blocked.
    pub(super) fn closure_guard_return(
        &self,
        stmt: &'tcx hir::Stmt<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Option<&'tcx Expr<'tcx>>)> {
        let expr = match stmt.kind {
            StmtKind::Expr(expr) | StmtKind::Semi(expr) => expr,
            StmtKind::Let(_) | StmtKind::Item(_) => return None,
        };
        let E::If(cond, yes, None) = expr.kind else {
            return None;
        };
        let E::Block(then, None) = yes.kind else {
            return None;
        };
        let returned = if then.stmts.is_empty() {
            then.expr?
        } else if let [stmt] = then.stmts
            && then.expr.is_none()
        {
            match stmt.kind {
                StmtKind::Expr(expr) | StmtKind::Semi(expr) => expr,
                StmtKind::Let(_) | StmtKind::Item(_) => return None,
            }
        } else {
            return None;
        };
        let E::Ret(value) = returned.kind else {
            return None;
        };
        Some((cond, value))
    }

    fn closure_simple_statements(
        &mut self,
        stmts: &'tcx [hir::Stmt<'tcx>],
    ) -> Result<Vec<String>, String> {
        let mut lines = Vec::new();
        for stmt in stmts {
            if let StmtKind::Expr(expr) | StmtKind::Semi(expr) = stmt.kind {
                if !self.check.expr_ty(expr).is_unit() {
                    return Err("iterator closure guard statement".into());
                }
                lines.push(self.expr(expr)?);
                continue;
            }
            let StmtKind::Let(local) = stmt.kind else {
                return Err("iterator closure guard statement".into());
            };
            if local.els.is_some() {
                return Err("iterator closure guard let else".into());
            }
            let Some(init) = local.init else {
                return Err("iterator closure guard uninitialized let".into());
            };
            let ty = self.check.pat_ty(local.pat);
            let value = self.direct_value(init)?;
            let base = self.unique_local(format!(
                "baClosureInit{}",
                init.hir_id.local_id.as_u32()
            ));
            lines.push(format!("let {base}: {} = {value}", self.ty(ty)?));
            self.bind_pattern(local.pat, &base, &mut lines)?;
        }
        Ok(lines)
    }

    fn closure_guard_value_parts(
        &mut self,
        stmts: &'tcx [hir::Stmt<'tcx>],
        tail: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        for (index, stmt) in stmts.iter().enumerate() {
            let Some((cond, returned)) = self.closure_guard_return(stmt) else {
                continue;
            };
            let mut lines = self.closure_simple_statements(&stmts[..index])?;
            let cond = self.expr(cond)?;
            let yes = match returned {
                Some(value) => self.direct_value(value)?,
                None => "()".to_string(),
            };
            let no = self.closure_guard_value_parts(&stmts[index + 1..], tail)?;
            lines.push(format!("if {cond} {{ {yes} }} else {{ {no} }}"));
            return Ok(block(&lines));
        }
        let mut lines = self.closure_simple_statements(stmts)?;
        if let Some(tail) = tail {
            lines.push(self.direct_value(tail)?);
        }
        Ok(block(&lines))
    }

    fn closure_has_guard_return(&self, b: &'tcx hir::Block<'tcx>) -> bool {
        b.stmts
            .iter()
            .any(|stmt| self.closure_guard_return(stmt).is_some())
    }

    // The mutable slice returned by a method that only projects storage of its
    // receiver, written back through that storage.
    fn projected_slice_place(
        &mut self,
        place: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, [], _) = place.kind else { return Ok(None) };
        if !crate::types::mutable_slice(self.check.expr_ty(place)) {
            return Ok(None);
        }
        let Some(method) = self.check.type_dependent_def_id(place.hir_id) else { return Ok(None) };
        let (implementation, site) = self.resolved(method, self.check.node_args(place.hir_id));
        let Some(owner) = self.exclusive_place(receiver, setup)? else { return Ok(None) };
        Ok(self.mir_mut_slice_place(implementation, site, owner).ok())
    }

    pub(crate) fn bind_pattern(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        base: &str,
        locals: &mut Vec<String>,
    ) -> Result<(), String> {
        let root = pat;
        let mut pat = pat;
        while let PatKind::Ref(inner, ..) = pat.kind {
            pat = inner;
        }
        // Match ergonomics can borrow each field of an affine pair. These
        // bindings are projections into the pair, with no materialized copy.
        let ty = self.check.pat_ty(root);
        // A whole enumerated pair can also be bound as a single place.
        // Projecting the index or borrowing the item never copies the item.
        let whole_pair = matches!(root.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            && matches!(ty.peel_refs().kind(), ty::Tuple(fields)
                if fields.len() == 2 && fields[0] == self.tcx.types.usize
                && matches!(fields[1].kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                    if self.tcx.is_diagnostic_item(sym::IteratorItem, def_id))));
        if matches!(ty.peel_refs().kind(), ty::Tuple(_))
            && !matches!(root.kind, PatKind::Wild)
            && !whole_pair
            && !matches!(pat.kind, PatKind::Tuple(parts, _) if parts.iter().all(|part| {
                match part.kind {
                    PatKind::Wild => true,
                    PatKind::Binding(_, key, _, None) =>
                        matches!(self.check.pat_binding_modes().get(key),
                            Some(&hir::BindingMode::REF) | Some(&hir::BindingMode::REF_MUT)),
                    _ => false,
                }
            }))
            && !self.plain_copy_data(ty)
            && !self.program.types.cloneable_data(ty)
        {
            return Err("non-scalar iterator tuple".into());
        }
        // A by-value pattern on a shared generic item copies it at the
        // start of the iteration. A later move must consume the local,
        // never an indexed place in the source view.
        let copied_item = matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not)
            if matches!(inner.kind(), ty::Param(_)) && *inner == self.check.pat_ty(pat)
                && self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id), *inner));
        match pat.kind {
            PatKind::Binding(mode, key, _, None)
                if mode == hir::BindingMode::MUT || mode == hir::BindingMode::NONE && copied_item =>
            {
                // A mutable by-value binding can be reassigned without writing
                // back to the source, even under a shared reference pattern.
                let ty = self.check.pat_ty(pat);
                if ty.is_ref() || self.program.types.borrowed(ty) {
                    return Err("mutable iterator reference binding".into());
                }
                let local = self.local_name(key);
                // A Blood loop lends its element. A Rust Copy binding can
                // escape the loop, so take an owned snapshot of that value.
                let value = if copied_item && self.storable.contains(&self.ty(ty)?) {
                    format!("{}.copy_value({base})", self.copy_witness(ty)?)
                } else if copied_item {
                    format!("({base}).clone()")
                } else {
                    base.to_owned()
                };
                locals.push(format!("let {local}: {} = {value}", self.ty(ty)?));
                self.bindings.insert(key, local);
                Ok(())
            }
            PatKind::Binding(_, key, _, None) => {
                self.bindings.insert(key, base.into());
                Ok(())
            }
            PatKind::Wild => Ok(()),
            PatKind::Struct(_, fields, _)
                if ty.ty_adt_def().is_some_and(|def| def.is_struct() && def.did().is_local())
                    && !self.program.types.is_partial_view(ty)
                    && self.closed_copy(ty)
                    && self.plain_copy_data(ty)
                    && fields.iter().all(|field| {
                        !field.ident.as_str().starts_with(|c: char| c.is_ascii_digit())
                            && matches!(field.pat.kind, PatKind::Wild | PatKind::Binding(
                                hir::BindingMode::NONE | hir::BindingMode::MUT, _, _, None
                            ))
                    }) =>
            {
                // An iterator item can itself be an expression. Evaluate it
                // once before destructuring, even if all fields are ignored.
                let item = self.unique_local("baRecord".into());
                locals.push(format!("let {item}: {} = {base}", self.ty(ty)?));
                self.bind_parts(pat, &item, locals)
            }
            PatKind::Slice(parts, None, []) => {
                let ty::Array(element, len) = ty.peel_refs().kind() else {
                    return Err("iterator array pattern type".into());
                };
                let Some(width) = crate::types::array_len(self.tcx, *len) else {
                    return Err("iterator array pattern width".into());
                };
                if width as usize != parts.len() || !self.closed_copy(*element) {
                    return Err("iterator array pattern payload".into());
                }
                for (position, part) in parts.iter().enumerate() {
                    self.bind_pattern(part, &format!("{base}[{position}]"), locals)?;
                }
                Ok(())
            }
            PatKind::Tuple(parts, dots) => {
                let ty::Tuple(fields) = ty.peel_refs().kind() else {
                    return Err("iterator tuple pattern type".into());
                };
                let index = |position| {
                    if let Some(split) = dots.as_opt_usize()
                        && position >= split
                    {
                        fields.len() - (parts.len() - position)
                    } else {
                        position
                    }
                };
                for (position, part) in parts.iter().enumerate() {
                    let access = if fields.len() == 1 && position == 0 {
                        format!("{base}.field0")
                    } else {
                        format!("{base}.{}", index(position))
                    };
                    self.bind_pattern(part, &access, locals)?;
                }
                Ok(())
            }
            _ => Err("iterator destructuring pattern".into()),
        }
    }

    // These inherent predicates inspect only the discriminant and need no
    // snapshot, even when the payload is not Copy.
    fn option_discriminant(&self, body: &hir::Body<'tcx>, input: Ty<'tcx>) -> bool {
        if let ty::Ref(_, value, hir::Mutability::Not) = *input.kind()
            && self.program.types.option_payload(value).is_some()
            && let E::MethodCall(_, receiver, [], _) = body.value.kind
            && let hir::PatKind::Binding(_, key, _, None) = body.params[0].pat.kind
            && let E::Path(ref path) = receiver.kind
            && self.check.qpath_res(path, receiver.hir_id) == Res::Local(key)
            && let Some(id) = self.check.type_dependent_def_id(body.value.hir_id)
        {
            self.program.types.is_option_method(id)
                && matches!(self.tcx.item_name(id).as_str(), "is_none" | "is_some")
        } else {
            false
        }
    }

    fn variant_predicate(&self, expr: &Expr<'tcx>) -> Option<rustc_span::Symbol> {
        let tcx = self.tcx;
        let ty::FnDef(id, _) = *self.check.expr_ty(expr).kind() else {
            return None;
        };
        if !matches!(expr.kind, E::Path(_))
            || id.is_local()
            || tcx.crate_name(id.krate).as_str() != "core"
            || tcx.trait_of_assoc(id).is_some()
        {
            return None;
        }
        let owner = tcx.type_of(tcx.impl_of_assoc(id)?).skip_binder();
        let name = tcx.item_name(id);
        match name.as_str() {
            "is_some" | "is_none"
                if tcx.is_lang_item(owner.ty_adt_def()?.did(), crate::LangItem::Option) =>
            {
                Some(name)
            }
            "is_ok" | "is_err" if result_parts(tcx, owner).is_some() => Some(name),
            _ => None,
        }
    }

    fn integer_text_item(&self, expr: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind() else {
            return None;
        };
        if id.is_local()
            || self.tcx.crate_name(id.krate).as_str() != "alloc"
            || !matches!(self.tcx.def_path_str(id).as_str(),
                "std::string::ToString::to_string" | "alloc::string::ToString::to_string")
        {
            return None;
        }
        let ty = args.skip_binder().type_at(0);
        (ty.is_integral() && !wide_int(ty)).then_some(ty)
    }

    // A Blood trait witness has one destination. Check every caller bound
    // for this source, including inherited bounds, against the selected site.

    fn into_callback_site(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(DefId, DefId, Ty<'tcx>, Ty<'tcx>)> {
        let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind() else {
            return None;
        };
        let tcx = self.tcx;
        let owner = tcx.trait_of_assoc(id)?;
        if !matches!(expr.kind, E::Path(_)) || !tcx.is_diagnostic_item(sym::Into, owner) {
            return None;
        }
        let args = args.skip_binder();
        let source = args.type_at(0);
        let target = args.type_at(1);
        if source.is_ref() || target.is_ref() {
            return None;
        }
        let site = (owner, id, source, target);
        if source == target {
            return Some(site);
        }
        let ty::Param(param) = source.kind() else {
            return None;
        };
        if !self.program.types.encodes_trait_type_parameters(owner) {
            return None;
        }
        let resolved = if self.program.functions[&self.key]
            .traits
            .contains(&(owner, param.index))
        {
            true
        } else {
            // The bound may reach the caller through supertraits. Ask the
            // trait solver whether this exact conversion is provable in the
            // caller environment: resolution then determines the conversion
            // uniquely, since coherence rules out competing implementations.
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let resolve_args = tcx.mk_args(&[source.into(), target.into()]);
            ty::Instance::try_resolve(tcx, env, id, resolve_args)
                .ok()
                .flatten()
                .is_some()
        };
        if !resolved {
            return None;
        }
        if target.is_primitive() && !crate::types::wide_int(target) {
            // Resolve the concrete primitive sources now: trait resolution is
            // sound during lowering but reenters query cycles when invoked
            // while the final program renders. Only pairs core really
            // provides are recorded; the emission pass renders them without
            // touching the solver again.
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let primitives = [
                tcx.types.bool,
                tcx.types.u8,
                tcx.types.u16,
                tcx.types.u32,
                tcx.types.u64,
                tcx.types.usize,
                tcx.types.i8,
                tcx.types.i16,
                tcx.types.i32,
                tcx.types.i64,
                tcx.types.isize,
                tcx.types.f32,
                tcx.types.f64,
            ];
            for primitive in primitives {
                let resolve_args = tcx.mk_args(&[primitive.into(), target.into()]);
                let provable = ty::Instance::try_resolve(tcx, env, id, resolve_args)
                    .ok()
                    .flatten()
                    .is_some();
                if !provable {
                    continue;
                }
                if let (Ok(source_name), Ok(target_name)) =
                    (self.program.types.blood(primitive), self.program.types.blood(target))
                {
                    self.program
                        .into_numeric_demands
                        .borrow_mut()
                        .push((source_name, target_name));
                }
            }
        }
        Some(site)
    }

    // A concrete `Into::into` item selected through the standard blanket
    // implementation is exactly the unique matching local `From::from`.
    // Coherence rules out a competing manual Into implementation. The
    // callback payload is consumed by that conversion, so move it.
    fn concrete_into_callback(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        names: &[&str],
    ) -> Result<Option<String>, String> {
        let [item] = names else {
            return Ok(None);
        };
        let ty::FnDef(id, into_args) = *self.check.expr_ty(expr).kind() else {
            return Ok(None);
        };
        if !matches!(expr.kind, E::Path(_))
            || !self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|owner| self.tcx.is_diagnostic_item(sym::Into, owner))
        {
            return Ok(None);
        }
        let into_args = into_args.skip_binder();
        if into_args.len() != 2 {
            return Ok(None);
        }
        let source = into_args.type_at(0);
        let target = into_args.type_at(1);
        // Numeric primitive pairs reach the reflexive blanket impl, whose
        // body is the lossless From widening: exactly the same bits as the
        // widening cast the conversion would perform.
        let numeric = |ty: Ty<'tcx>| matches!(ty.kind(), ty::Uint(_)) && !wide_int(ty);
        if source == target && numeric(source) {
            return Ok(Some((*item).to_owned()));
        }
        if numeric(source)
            && numeric(target)
            && let ty::Uint(uint) = target.kind()
        {
            let suffix = match uint {
                ty::UintTy::U8 => "u8",
                ty::UintTy::U16 => "u16",
                ty::UintTy::U32 => "u32",
                ty::UintTy::U64 | ty::UintTy::Usize => "u64",
                _ => return Ok(None),
            };
            return Ok(Some(format!("({item}).to_{suffix}()")));
        }
        if source == target
            || into_args.has_non_region_param()
            || [source, target].iter().any(|&ty| {
                self.program.types.borrowed(ty) || !self.program.types.snapshot_cloneable_data(ty)
            })
        {
            return Ok(None);
        }
        // Numeric primitive pairs reach the reflexive blanket impl, whose
        // body is the lossless From widening: exactly the same bits as the
        // widening cast the conversion would perform.
        let numeric = |ty: Ty<'tcx>| matches!(ty.kind(), ty::Uint(_)) && !wide_int(ty);
        if numeric(source)
            && numeric(target)
            && let ty::Uint(uint) = target.kind()
        {
            let suffix = match uint {
                ty::UintTy::U8 => "u8",
                ty::UintTy::U16 => "u16",
                ty::UintTy::U32 => "u32",
                ty::UintTy::U64 | ty::UintTy::Usize => "u64",
                _ => return Ok(None),
            };
            return Ok(Some(format!("({item}).to_{suffix}()")));
        }
        let Some((key, name)) = self.find_error_conversion(source, target) else {
            return Ok(None);
        };
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![None],
        });
        Ok(Some(format!("{name}(move {item})")))
    }

    pub(super) fn iterator_callback(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        names: &[&str],
        setup: &mut Vec<String>,
    ) -> Code {
        // Rust implements FnMut for &mut F by forwarding to the same
        // callable object. A reborrowed callable parameter can therefore be
        // invoked without consuming or copying the parameter.
        let callable_local = |inner: &'tcx Expr<'tcx>| {
            let E::Path(ref path) = inner.kind else {
                return None;
            };
            let Res::Local(key) = self.check.qpath_res(path, inner.hir_id) else {
                return None;
            };
            let ty::Param(param) = self.check.expr_ty(inner).kind() else {
                return None;
            };
            self.program.functions[&self.key]
                .callables
                .get(&param.index)
                .map(|callable| (key, callable.moves.clone()))
        };
        let reborrowed = match expr.kind {
            E::AddrOf(_, hir::Mutability::Mut, inner) => callable_local(inner),
            _ => None,
        };
        if let Some((key, moves)) = reborrowed.or_else(|| callable_local(expr)) {
            let callee = self
                .bindings
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.local_name(key));
            let inputs = names
                .iter()
                .enumerate()
                .map(|(index, name)| {
                    if moves.get(index).copied().unwrap_or(false) {
                        format!("move {name}")
                    } else {
                        (*name).to_owned()
                    }
                })
                .collect::<Vec<_>>();
            return Ok(format!("{callee}({})", inputs.join(", ")));
        }
        if let ty::FnPtr(sig_tys, header) = self.check.expr_ty(expr).kind() {
            // A function pointer carries no environment, so the same callee
            // object can be evaluated once before the loop and invoked once
            // per item. Restrict inputs to Copy data: by-value affine inputs
            // would need move ownership tracking through arbitrary adaptors.
            let sig = sig_tys.skip_binder();
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let input_exact = |input: &ty::Ty<'tcx>| {
                if !self.program.types.is_copy(*input) {
                    return false;
                }
                match input.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => {
                        inner.is_freeze(self.tcx, env)
                    }
                    ty::Ref(..) => false,
                    _ => true,
                }
            };
            if header.safety().is_unsafe()
                || header.c_variadic()
                || sig.inputs().len() != names.len()
                || !sig.inputs().iter().all(input_exact)
                || self.program.types.borrowed(sig.output())
                || !matches!(expr.kind, E::Path(_))
            {
                return Err("iterator fn pointer callback".into());
            }
            let n = expr.hir_id.local_id.as_u32();
            let callee = self.unique_local(format!("baIteratorCallee{n}"));
            setup.push(format!(
                "let {callee}: {} = {}",
                self.ty(self.check.expr_ty(expr))?,
                self.expr(expr)?
            ));
            return Ok(format!("{callee}({})", names.join(", ")));
        }
        let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind() else {
            return self.closure(expr, names, setup);
        };
        // A block returning a function item may have effects even on an
        // empty iterator. Only a path can be replaced by its resolved item.
        if !matches!(expr.kind, E::Path(_)) {
            return Err("iterator callback is not a closure".into());
        }
        if id.is_local()
            && matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..))
            && args.skip_binder().iter().all(|a| a.as_region().is_some())
            && let [item] = names
        {
            let sig = normalized_signature(self.tcx, Key::original(id))?;
            if matches!(sig.inputs(), [ty] if crate::types::shared_str(*ty)) {
                // Blood owns the text even when Rust stores a borrowed
                // string. The source may still be read after this call.
                return self.tuple_constructor(id, sig.output(), &format!("({item}).clone()"));
            }
            return self.scalar_constructor(id, sig, item);
        }
        if self.tcx.trait_of_assoc(id).is_some() {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if let Ok(Some(instance)) =
                ty::Instance::try_resolve(self.tcx, env, id, args.skip_binder())
                && instance.def_id() != id
                && self.tcx.generics_of(instance.def_id()).count() == 0
                && !instance.args.has_non_region_param()
                && !instance.args.has_escaping_bound_vars()
                && (instance.def_id().is_local()
                    || self.program.types.imported_functions.contains(&instance.def_id()))
            {
                return self.callback(instance.def_id(), instance.args, names, true);
            }
        }
        // A trait function item can resolve to a generic local impl even
        // when the mapped input and output are already concrete scalars.
        // Reuse the same instance and effect checks as the fn binding.
        if let [item] = names
            && self.tcx.trait_of_assoc(id).is_some()
            && self.tcx.opt_associated_item(id).is_some_and(|assoc| !assoc.is_method())
            && let Some(_) = self.expr_local(expr)
            && !track_caller(self.tcx, id)
            && let Ok(Some(instance)) = ty::Instance::try_resolve(
                self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id), id, args.skip_binder(),
            )
            && instance.def_id().is_local() && !instance.args.is_empty()
            && !instance.args.has_non_region_param()
            && let sig = self.tcx.fn_sig(id).instantiate(self.tcx, args.skip_binder()).skip_normalization().skip_binder()
            && sig.safety().is_safe() && sig.inputs().len() == 1
            && [sig.inputs()[0], sig.output()].iter().all(|t|
                matches!(t.kind(), ty::Int(_) | ty::Uint(_) | ty::Float(_)) && !wide_int(*t))
        {
            let callee = self.function_value(expr, None)?;
            return Ok(format!("{callee}({item})"));
        }
        if let Some(tr) = self.tcx.trait_of_assoc(id)
            && let [item] = names
        {
            let site = args.skip_binder();
            let implementor = site.first().and_then(|arg| arg.as_type());
            let exact_bound = implementor.is_some_and(|implementor| {
                matches!(implementor.kind(), ty::Param(param)
                    if self.program.functions[&self.key]
                        .traits
                        .contains(&(tr, param.index)))
            }) && self.tcx.param_env(self.id).caller_bounds().any(|clause| {
                clause.as_trait_clause().is_some_and(|bound| {
                    let no_vars = bound.no_bound_vars();
                    no_vars.is_some_and(|bound| {
                        bound.polarity == ty::ClausePolarity::Positive
                            && bound.def_id() == tr
                            && bound.trait_ref.args == site
                    })
                })
            });
            let method_shape = self
                .tcx
                .opt_associated_item(id)
                .is_some_and(|item| !item.is_method())
                && !self.tcx.generics_of(id).own_params.iter().any(|param| {
                    matches!(
                        param.kind,
                        ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                    )
                })
                && !track_caller(self.tcx, id);
            if method_shape && (exact_bound || (
                self.program.functions[&self.key].nested_projections.contains_key(&site.type_at(0))
                && self.projected_conversion_bound(tr, id, site).is_some()
            )) {
                let sig = self.tcx.instantiate_bound_regions_with_erased(
                    self.tcx
                        .fn_sig(id)
                        .instantiate(self.tcx, site)
                        .skip_normalization(),
                );
                if sig.safety().is_safe()
                    && sig.inputs().len() == 1
                    && !sig.inputs()[0].is_ref()
                    && !sig.output().is_ref()
                {
                    return self.lower_operation(expr, tr, id, &[], false, Some(site), &[item]);
                }
            }
        }
        if id.is_local() || self.program.types.imported_functions.contains(&id) {
            return self.callback(id, args.skip_binder(), names, true);
        }
        // A shared-receiver trait method used as a function item (for
        // example the method reference in Option::map) is the same virtual
        // operation as a direct call. The payload binding already denotes
        // the shared receiver inside the enclosing combinator.
        if let [item] = names
            && matches!(expr.kind, E::Path(_))
            && let Some(tr) = self.tcx.trait_of_assoc(id)
        {
            let declaration_sig = self.tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_normalization()
                .skip_binder();
            let method_own_generics = self.tcx.generics_of(id).own_params.iter().any(|param| {
                matches!(
                    param.kind,
                    ty::GenericParamDefKind::Type { .. } | ty::GenericParamDefKind::Const { .. }
                )
            });
            if declaration_sig.inputs().len() == 1
                && matches!(declaration_sig.inputs()[0].kind(),
                    ty::Ref(_, inner, hir::Mutability::Not) if *inner == self.tcx.types.self_param)
                && !method_own_generics
                && matches!(args.skip_binder().type_at(0).kind(), ty::Param(_) | ty::Alias(..))
            {
                return self.lower_operation(
                    expr,
                    tr,
                    id,
                    &[],
                    false,
                    Some(args.skip_binder()),
                    &[item],
                );
            }
        }
        if let [item] = names
            && let Some(test) = self.variant_predicate(expr)
        {
            return Ok(format!("({item}).{test}()"));
        }
        if let [item] = names
            && let Some(ty) = self.integer_text_item(expr)
        {
            return self.integer_text(ty, item.to_string(), expr.hir_id.local_id.as_u32());
        }
        let tcx = self.tcx;
        if let Some(result) = self.concrete_into_callback(expr, names)? {
            return Ok(result);
        }
        if let [item] = names
            && let Some((tr, method, source, target)) = self.into_callback_site(expr)
        {
            // The standard reflexive From impl precludes a competing Into.
            if source == target {
                return Ok(format!("move {item}"));
            }
            let Some(target_param) = tcx.generics_of(tr).own_params.iter().find(|param| {
                matches!(param.kind, ty::GenericParamDefKind::Type { .. })
                    && param.name != rustc_span::kw::SelfUpper
            }) else {
                return Err("iterator callback is not a closure".into());
            };
            let target = type_param_name(target_param.name, target_param.index);
            let name = format!("into_{target}");
            let owner = crate::types::trait_name(tcx, tr);
            self.operations.push(Operation {
                owner: tr,
                method,
                declaration: format!("fn {name}(move arg0: Self) -> {target}"),
                result: target,
                name: name.clone(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
            // The iterator item binding is produced for this single call and
            // is not reused. Moving it is exact even for Copy implementors.
            return Ok(format!("{owner}.{name}(move {item})"));
        }
        let name = tcx.item_name(id);
        if let [left, right] = names
            && matches!(name.as_str(), "min" | "max")
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Ord, tr))
        {
            // Only the concrete primitive implementation has this ordering.
            let ty = args.skip_binder().type_at(0);
            if ty.is_integral() && !wide_int(ty) {
                let op = if name.as_str() == "min" { "<" } else { ">" };
                return Ok(format!(
                    "if {left} {op} {right} {{ {left} }} else {{ {right} }}"
                ));
            }
        }
        self.closure(expr, names, setup)
    }

    // Blood stores a shared reference inside an aggregate as a value.
    // Mutating a Cell through this copy would silently lose the write.
    pub(super) fn has_interior_borrow(&self, ty: Ty<'tcx>) -> bool {
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
            matches!(part.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                if !inner.has_non_region_param() && !inner.is_freeze(self.tcx, env))
        })
    }

    // Only a direct Rayon slice traversal can be serialized. Resolve the
    // adjusted receiver too: a custom conversion can return IterMut while
    // modifying other state or selecting only a subslice.
    pub(super) fn parallel_slice_owner(&self, iter: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, owner, [], _) = iter.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(iter.hir_id)?;
        let tr = self.tcx.trait_of_assoc(id)?;
        let cursor = self.check.expr_ty(iter).ty_adt_def()?;
        let adjusted = self.check.expr_ty_adjusted(owner).peel_refs();
        if tr.is_local()
            || cursor.did().krate != tr.krate
            || !self.fixed_local(owner)
            || self.tcx.item_name(id).as_str() != "par_iter_mut"
            || self.tcx.def_path_str(tr) != "rayon::iter::IntoParallelRefMutIterator"
            || self.tcx.def_path_str(cursor.did()) != "rayon::slice::IterMut"
            || !(adjusted.is_slice() || self.program.types.vec_element(adjusted).is_some())
        {
            return None;
        }
        Some(owner)
    }

    // Admit only total scalar operations. A panic partway through a loop
    // could expose a different subset of writes under a parallel schedule.
    fn parallel_scalar_expr(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let ty = self.check.expr_ty(expr);
        if self
            .check
            .expr_adjustments(expr)
            .iter()
            .any(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
        {
            return false;
        }
        let callable_param = |value: &'tcx Expr<'tcx>| {
            // A transparent callback parameter is a pure value in the parallel
            // loop: it is Fn + Sync, so it cannot capture mutable state in safe
            // Rust, and any effectful body fails translation on its own.
            let E::Path(ref path) = value.kind else {
                return false;
            };
            let Res::Local(key) = self.check.qpath_res(path, value.hir_id) else {
                return false;
            };
            let ty::Param(param) = self.check.expr_ty(value).kind() else {
                return false;
            };
            self.program.functions[&self.key].callables.contains_key(&param.index)
                && self.expr_local(value) == Some(key)
        };
        match expr.kind {
            E::Path(ref path) => match self.check.qpath_res(path, expr.hir_id) {
                Res::Local(_) => {
                    let ty = ty.peel_refs();
                    ty.is_primitive()
                        || matches!(ty.kind(), ty::Array(element, _) if element.is_primitive())
                        || callable_param(expr)
                }
                Res::Def(hir::def::DefKind::AssocFn, _) => true,
                _ => false,
            },
            E::Block(..) | E::DropTemps(_) | E::Assign(..) | E::Lit(_) => true,
            E::Cast(inner, _) => ty.is_numeric() && self.check.expr_ty(inner).is_numeric(),
            E::Unary(UnOp::Deref, inner) => self.check.expr_ty(inner).is_ref(),
            E::Binary(_, lhs, rhs) => {
                ty.is_floating_point()
                    && self.check.expr_ty(lhs) == ty
                    && self.check.expr_ty(rhs) == ty
            }
            E::MethodCall(_, receiver, _, _) => {
                if let Some((table, index)) = self.unchecked_slice_method(expr, false) {
                    // A byte converted to usize is in bounds for every such table.
                    return matches!(self.check.expr_ty(table).kind(), ty::Array(_, n)
                        if crate::types::array_len(self.tcx, *n).is_some_and(|len| len >= 256))
                        && matches!(index.kind, E::Cast(byte, _) if self.check.expr_ty(byte) == self.tcx.types.u8);
                }
                self.check.expr_ty(receiver).peel_refs().is_integral()
                    && self
                        .check
                        .type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| {
                            self.tcx.crate_name(id.krate).as_str() == "core"
                                && self.tcx.trait_of_assoc(id).is_none()
                                && matches!(
                                    self.tcx.item_name(id).as_str(),
                                    "wrapping_add" | "wrapping_sub" | "wrapping_mul"
                                )
                        })
            }
            E::Call(fun, _) if callable_param(fun) => true,
            E::Call(fun, [_, _]) => {
                matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                    if ty.is_floating_point()
                        && matches!(self.tcx.crate_name(id.krate).as_str(), "core" | "std")
                        && self.tcx.trait_of_assoc(id).is_none()
                        && matches!(self.tcx.item_name(id).as_str(), "min" | "max"))
            }
            _ => false,
        }
    }

    // `*T::method(slice) = value` for a trait method that views a slice as a
    // generic Copy value. The BaView witness performs the write in place.
    pub(super) fn projected_view_target(
        &self,
        place: &'tcx Expr<'tcx>,
    ) -> Option<(Ty<'tcx>, Ty<'tcx>, DefId, DefId, &'tcx Expr<'tcx>)> {
        let E::Unary(UnOp::Deref, call) = place.kind else { return None };
        let E::Call(fun, [arg]) = call.kind else { return None };
        let ty::FnDef(method, args) = *self.check.expr_ty(fun).kind() else { return None };
        let args = args.skip_binder();
        let owner = self.tcx.trait_of_assoc(method)?;
        let target = self.check.expr_ty(place);
        if self.key.args.is_some()
            || !matches!(target.kind(), ty::Param(_))
            || args.types().collect::<Vec<_>>() != [target]
            || args.iter().any(|arg| arg.as_const().is_some())
            || !self.trait_bound_proven(owner, target)
            || !self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), target)
        {
            return None;
        }
        let sig = self.tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        if sig.safety().is_unsafe()
            || !matches!((sig.inputs(), sig.output().kind()),
                ([arg], ty::Ref(out, t, hir::Mutability::Mut))
                if t.is_param(0) && matches!(arg.kind(),
                    ty::Ref(region, slice, hir::Mutability::Mut)
                    if region == out && !region.is_static() && slice.is_slice()))
        {
            return None;
        }
        let element = self.copy_sequence_element(self.check.expr_ty_adjusted(arg))?;
        Some((target, element, owner, method, arg))
    }

    pub(super) fn projected_view_witness(
        &mut self,
        target: Ty<'tcx>,
        element: Ty<'tcx>,
        owner: DefId,
        method: DefId,
    ) -> String {
        let tcx = self.tcx;
        let witness = format!("BaView_{}_{}", crate::types::trait_name(tcx, owner), ident(tcx.item_name(method)));
        let view_args = tcx.mk_args(&[target.into(), element.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern(&witness), view_args));
        if element.has_non_region_param() {
            let storage = tcx.mk_args(&[element.into()]);
            self.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
        }
        self.program.types.witness_declarations.borrow_mut().insert(
            witness.clone(),
            format!("pub trait {witness}<T> {{
    fn prepare(mut data: [T], start: u64, end: u64, tag: Option<Self>) -> ()
    fn get(data: [T], start: u64, end: u64) -> Self
    fn put(mut data: [T], start: u64, end: u64, move value: Self) -> ()
}}"),
        );
        witness
    }

    pub(super) fn rayon_trait_method(&self, id: DefId, owner: &str, name: &str) -> bool {
        self.tcx.item_name(id).as_str() == name
            && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                self.tcx.crate_name(tr.krate).as_str() == "rayon" && self.tcx.item_name(tr).as_str() == owner
            })
    }

    pub(super) fn rayon_method(&self, expr: &'tcx Expr<'tcx>, name: &str, owner: &str) -> bool {
        self.check
            .type_dependent_def_id(expr.hir_id)
            .filter(|_| matches!(expr.kind, E::MethodCall(..)))
            .is_some_and(|id| {
                self.tcx.item_name(id).as_str() == name
                    && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                        self.tcx.crate_name(tr.krate).as_str() == "rayon" && self.tcx.item_name(tr).as_str() == owner
                    })
            })
    }

    // Purity gate shared by every parallel for_each lowering: only total
    // scalar operations plus calls to transparent Fn + Sync callbacks and
    // uses of the per-element iteration parameters. A panic partway through
    // a loop could expose a different subset of writes under a parallel
    // schedule, and any other effect would be order-visible.
    fn parallel_for_each_scan(&self, callback: &'tcx Expr<'tcx>) -> Result<&'tcx hir::Closure<'tcx>, String> {
        let E::Closure(closure) = callback.kind else {
            return Err("parallel for_each callback capture".into());
        };
        // Iteration parameters are per-element values: the disjointness of
        // the parallel mutable iteration is enforced by the Rust type system,
        // so reads and writes through them stay confined to one element under
        // every schedule.
        let mut item_params = Vec::new();
        fn collect_bindings<'tcx>(pat: &'tcx Pat<'tcx>, out: &mut Vec<hir::HirId>) {
            struct Collect<'x, 'tcx> {
                out: &'x mut Vec<hir::HirId>,
                marker: std::marker::PhantomData<&'tcx ()>,
            }
            impl<'tcx> intravisit::Visitor<'tcx> for Collect<'_, 'tcx> {
                fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
                    if let PatKind::Binding(_, key, _, _) = pat.kind {
                        self.out.push(key);
                    }
                    intravisit::walk_pat(self, pat);
                }
            }
            intravisit::Visitor::visit_pat(&mut Collect { out, marker: std::marker::PhantomData }, pat);
        }
        for param in self.tcx.hir_body(closure.body).params {
            collect_bindings(param.pat, &mut item_params);
        }
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            item_params: Vec<hir::HirId>,
            valid: bool,
        }
        impl<'tcx> Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                let item_use = match expr.kind {
                    E::Path(hir::QPath::Resolved(_, path)) => {
                        matches!(path.res, Res::Local(key) if self.item_params.contains(&key))
                    }
                    _ => false,
                };
                self.valid &= self.lower.parallel_scalar_expr(expr) || item_use;
                if self.valid {
                    intravisit::walk_expr(self, expr);
                }
            }
        }
        let mut scan = Scan {
            lower: self,
            item_params,
            valid: true,
        };
        scan.visit_expr(self.tcx.hir_body(closure.body).value);
        if !scan.valid {
            return Err("parallel for_each callback capture".into());
        }
        Ok(closure)
    }

    pub(super) fn parallel_slice_for_each(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        method: DefId,
    ) -> Code {
        let source = self
            .expr_local(recv)
            .and_then(|key| self.lazy_iterators.remove(&key))
            .unwrap_or(recv);
        // Rows are disjoint and the callback is Fn, so the sequential order is
        // one of the schedules rayon may pick.
        if self.rayon_method(source, "enumerate", "IndexedParallelIterator")
            && let Some(code) = self.mutable_slice_for_each(source, callback)?
        {
            return Ok(code);
        }
        let owner = match self.parallel_slice_owner(source) {
            Some(owner) => owner,
            None => {
                // Pixel-parallel iterators yield the same items in the same
                // indexed order as their sequential counterparts: each pixel
                // is a disjoint subslice enforced by the type system, and the
                // callback is Fn + Sync. With a pure callback the sequential
                // lowering is one of the schedules rayon may pick.
                self.parallel_for_each_scan(callback)?;
                return match self.mutable_projected_for_each_parallel(source, callback, method) {
                    Ok(Some(code)) => Ok(code),
                    Ok(None) => Err("parallel mutable slice conversion".into()),
                    Err(error) => Err(error),
                };
            }
        };
        let ty = self.check.expr_ty(owner).peel_refs();
        let E::Path(ref path) = owner.kind else {
            return Err("parallel mutable slice conversion".into());
        };
        let mut place = self.path(owner, path)?;
        if !(ty.is_slice() || self.program.types.vec_element(ty).is_some()) {
            let field = self
                .deref_vec_field(ty, true)
                .ok_or("parallel mutable slice conversion")?;
            place = format!("{place}.{field}");
        }

        self.parallel_for_each_scan(callback)?;
        let item = self.unique_local(format!("baItem{}", recv.hir_id.local_id.as_u32()));
        let mut setup = Vec::new();
        let body = self.iterator_callback(callback, &[&item], &mut setup)?;
        setup.push(format!("for {item} in mut {place} {}", block(&[body])));
        Ok(block(&setup))
    }

    // ParallelIterator::collect into a Vec preserves index order for the
    // indexed sources used here (ranges and shared slices), and the map
    // callback is Fn + Sync. Safe Rust rules out data races, so the
    // sequential order is one of the schedules rayon may pick and every
    // iteration observes the same inputs. Outputs land in a fresh vector
    // invisible to other iterations, so even a mid-loop panic matches.
    pub(super) fn parallel_collect(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Code {
        let out = self.check.expr_ty(e);
        let Some(element) = self.program.types.vec_element(out) else {
            return Err("parallel collect output".into());
        };
        if let ty::Adt(_, args) = out.kind()
            && !self.program.types.global_allocator(args)
        {
            return Err("parallel collect output".into());
        }
        let E::MethodCall(_, inner, [mapper], _) = recv.kind else {
            return Err("parallel collect chain".into());
        };
        if !self.rayon_method(recv, "map", "ParallelIterator") {
            return Err("parallel collect chain".into());
        }
        let E::MethodCall(_, source, [], _) = inner.kind else {
            return Err("parallel collect source".into());
        };
        let n = e.hir_id.local_id.as_u32();
        let item = self.unique_local(format!("baItem{n}"));
        let acc = self.unique_local(format!("baAcc{n}"));
        let mapped = self.unique_local(format!("baMapped{n}"));
        let blood_element = self.ty(element)?;
        let mut setup = Vec::new();
        let body = self.iterator_callback(mapper, &[&item], &mut setup)?;
        let push = if self.program.types.is_copy(element) {
            format!("{acc}.push({mapped})")
        } else {
            format!("{acc}.push(move {mapped})")
        };
        let loop_body = block(&[format!("let {mapped} = {body}"), push]);
        if self.rayon_method(inner, "into_par_iter", "IntoParallelIterator") {
            let range = matches!(
                self.check.expr_ty(source).kind(),
                ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
            );
            if !range {
                return Err("parallel collect source".into());
            }
            let Some((start, end, inclusive)) = self.range_bounds(source, &mut setup)? else {
                return Err("parallel collect source".into());
            };
            if inclusive {
                return Err("parallel collect source".into());
            }
            setup.push(format!("let {acc}: Vec<{blood_element}> = []"));
            setup.push(format!("for {item} in {start}..{end} {loop_body}"));
            setup.push(acc);
            return Ok(block(&setup));
        }
        if self.rayon_method(inner, "par_iter", "IntoParallelRefIterator") {
            let owner_ty = self.check.expr_ty(source).peel_refs();
            let target_ty = self.check.expr_ty_adjusted(source).peel_refs();
            let source_element = if target_ty.is_slice() {
                match target_ty.kind() {
                    ty::Slice(elem) => Some(*elem),
                    _ => None,
                }
            } else {
                self.program.types.vec_element(target_ty)
            };
            let Some(source_element) = source_element else {
                return Err("parallel collect source".into());
            };
            if !self.program.types.is_copy(source_element) {
                return Err("parallel collect element".into());
            }
            let E::Path(ref path) = source.kind else {
                return Err("parallel collect source".into());
            };
            let mut place = self.path(source, path)?;
            if !(owner_ty.is_slice() || self.program.types.vec_element(owner_ty).is_some()) {
                let field = self
                    .deref_vec_field(owner_ty, false)
                    .ok_or("parallel collect source")?;
                place = format!("{place}.{field}");
            }
            setup.push(format!("let {acc}: Vec<{blood_element}> = []"));
            setup.push(format!("for {item} in {place} {loop_body}"));
            setup.push(acc);
            return Ok(block(&setup));
        }
        Err("parallel collect source".into())
    }

    pub(super) fn closure(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        names: &[&str],
        setup: &mut Vec<String>,
    ) -> Code {
        let expr = match expr.kind {
            E::Path(ref path)
                if let Res::Local(key) = self.check.qpath_res(path, expr.hir_id)
                    && let Some(&local) = self.local_closures.get(&key) =>
            {
                local
            }
            _ => expr,
        };
        if let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind()
            && id.is_local()
        {
            if matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..))
                && matches!(expr.kind, E::Path(_))
                && args.skip_binder().iter().all(|a| a.as_region().is_some())
                && let [item] = names
            {
                let sig = normalized_signature(self.tcx, Key::original(id))?;
                if matches!(sig.inputs(), [ty] if crate::types::shared_str(*ty)) {
                    // Blood owns the text even when Rust stores a borrowed
                    // string. The source may still be read after this call.
                    return self.tuple_constructor(id, sig.output(), &format!("({item}).clone()"));
                }
                return self.scalar_constructor(id, sig, item);
            }
            if !matches!(expr.kind, E::Path(_)) {
                return Err("effectful function callback expression".into());
            }
            return self.callback(id, args.skip_binder(), names, true);
        }
        if let Some(result) = self.concrete_into_callback(expr, names)? {
            return Ok(result);
        }
        if let [item] = names
            && let Some(callback) = self.text_callback(expr)
        {
            return Ok(match callback {
                TextCallback::Trim => {
                    self.helper("baTrim");
                    format!("baTrim({item})")
                }
                // Clone the full slice so both str and view str (from
                // split) produce owned text, even for empty pieces.
                TextCallback::Copy => format!("({item})[0..].clone()"),
                TextCallback::Len => format!("({item}).len()"),
                TextCallback::IsEmpty => format!("({item}).is_empty()"),
            });
        }
        // Lossless numeric conversions, as in map(u32::from).
        if let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind()
            && let [name] = names
            && self.tcx.item_name(id).as_str() == "from"
            && self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::From, tr))
        {
            let args = args.skip_binder();
            let (dest, source) = (args.type_at(0), args.type_at(1));
            if [dest, source]
                .iter()
                .all(|ty| ty.is_numeric() && !wide_int(*ty))
            {
                let (dest, source) = (self.ty(dest)?, self.ty(source)?);
                return Ok(if dest == source {
                    name.to_string()
                } else {
                    let n = expr.hir_id.local_id.as_u32();
                    let cast = self.unique_local(format!("baCast{n}"));
                    block(&[
                        format!("let {cast}: {source} = {name}"),
                        format!("{cast}.to_{dest}()"),
                    ])
                });
            }
        }
        if matches!(expr.kind, E::Path(_))
            && let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind()
        {
            let tcx = self.tcx;
            let name = tcx.item_name(id);
            if matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
                && tcx.trait_of_assoc(id).is_none()
                && let Some(imp) = tcx.impl_of_assoc(id)
                && matches!(
                    tcx.type_of(imp).skip_binder().kind(),
                    ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)
                )
            {
                match (name.as_str(), names) {
                    ("sin_cos", [item]) => {
                        let ty = tcx.type_of(imp).skip_binder();
                        let n = expr.hir_id.local_id.as_u32();
                        return Ok(self.sin_cos(ty, n, item.to_string()));
                    }
                    ("floor" | "to_bits", [item]) => return Ok(format!("({item}).{name}()")),
                    // Keep the numeric operand on NaN. The pinned Rust
                    // AArch64 code uses FMINNM/FMAXNM: opposite signed zeroes
                    // select -0 for min and +0 for max. Other targets retain
                    // the observed right-operand tie behavior.
                    ("min" | "max", [a, b]) => {
                        let min = name.as_str() == "min";
                        let op = if min { "<" } else { ">" };
                        let normal = format!("if {b} != {b} || {a} {op} {b} {{ {a} }} else {{ {b} }}");
                        if tcx.sess.target.arch.desc() == "aarch64" {
                            let sign = if min { ">" } else { "<" };
                            return Ok(format!("if {a} == 0.0 && {b} == 0.0 {{ if ({a}).to_bits() {sign} ({b}).to_bits() {{ {a} }} else {{ {b} }} }} else {{ {normal} }}"));
                        }
                        return Ok(normal);
                    }
                    _ => {}
                }
            }
            if let [item] = names
                && matches!(tcx.crate_name(id.krate).as_str(), "core" | "alloc")
                && tcx.trait_of_assoc(id).is_none()
                && let Some(imp) = tcx.impl_of_assoc(id)
            {
                let owner = tcx.type_of(imp).skip_binder();
                if name.as_str() == "as_ref"
                    && owner.ty_adt_def().is_some_and(|def| {
                        tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    })
                {
                    // Option::as_ref rewraps a shared payload. A Blood snapshot
                    // can stand in for it only if the representations coincide.
                    let signature = tcx.fn_sig(id).instantiate(tcx, args.skip_binder());
                    let signature = tcx.instantiate_bound_regions_with_erased(signature.skip_normalization());
                    let input = signature.inputs()[0].peel_refs();
                    let target = args.skip_binder().type_at(0);
                    if self.ty(input)? != self.ty(signature.output())?
                        || !self.program.types.cloneable_data(target)
                        || self.handwritten_clone(target)
                    {
                        return Err("Option::as_ref callback representation".into());
                    }
                    return Ok((*item).to_string());
                }
                if name.as_str() == "to_vec" && owner.is_slice() {
                    let element = args.skip_binder().type_at(0);
                    if element.has_non_region_param()
                        || self.program.types.borrowed(element)
                        || !self.plain_copy_data(element)
                        || self.handwritten_clone(element)
                    {
                        return Err("unsupported slice clone callback".into());
                    }
                    return Ok(format!("({item}).to_vec()"));
                }
                if matches!(name.as_str(), "len" | "is_empty")
                    && (owner.is_slice()
                        || owner.ty_adt_def().is_some_and(|def| {
                            tcx.is_diagnostic_item(sym::Vec, def.did())
                                || tcx.is_lang_item(def.did(), crate::LangItem::String)
                        }))
                {
                    return Ok(format!("({item}).{name}()"));
                }
                if owner.is_char() && name.as_str() == "len_utf16" {
                    // Rust chars are Unicode scalar values, never surrogates.
                    return Ok(format!("if {item} < 65536 {{ 1u64 }} else {{ 2u64 }}"));
                }
                if (owner.is_char() || owner == tcx.types.u8)
                    && let Some(predicate) = calls::ascii_predicate(name.as_str())
                {
                    return Ok(calls::ascii_ranges(item, predicate));
                }
                if owner.is_char() {
                    if let Some(helper) = match name.as_str() {
                        "from_u32" => Some("baCharFromU32"),
                        "len_utf8" => Some("baCharWidth"),
                        _ => crate::helpers::char_predicate(name.as_str()).map(|(helper, _)| helper),
                    } {
                        self.helper(helper);
                        return Ok(format!("{helper}({item})"));
                    }
                }
            }
        }
        let E::Closure(closure) = expr.kind else {
            return Err("iterator callback is not a closure".into());
        };
        let body = self.tcx.hir_body(closure.body);
        if body.params.len() != names.len() {
            return Err("closure arity".into());
        }
        let bindings = body.params.iter().zip(names).map(|(param, name)| (param.pat, *name));
        self.inline_iterator_closure(closure, bindings, setup)
    }

    pub(crate) fn inline_iterator_closure<'a>(
        &mut self,
        closure: &'tcx hir::Closure<'tcx>,
        bindings: impl IntoIterator<Item = (&'tcx Pat<'tcx>, &'a str)>,
        setup: &mut Vec<String>,
    ) -> Code {
        let body = self.tcx.hir_body(closure.body);
        // A closure's Err is an iterator item. Inlining it as a Blood failure
        // would instead exit the enclosing function, even for map(...).count().
        if result_parts(self.tcx, self.check.expr_ty(body.value)).is_some()
            && !self.closure_result_value
        {
            return Err("Result-valued iterator callback".into());
        }
        self.inline_closure_body(closure, bindings, setup)
    }

    pub(super) fn inline_closure_body<'a>(
        &mut self,
        closure: &'tcx hir::Closure<'tcx>,
        bindings: impl IntoIterator<Item = (&'tcx Pat<'tcx>, &'a str)>,
        setup: &mut Vec<String>,
    ) -> Code {
        let body = self.tcx.hir_body(closure.body);
        // Bind owned captures once, before later arguments can reinitialize
        // the moved-from variable. A moved &mut or &Cell still points at
        // the original storage, even though &Cell itself is Copy.
        let outer = self.bindings.clone();
        let closure_id = self.tcx.local_def_id_to_hir_id(closure.def_id);
        for (i, capture) in self.tcx.closure_captures(closure.def_id).iter().enumerate() {
            let ty = self.check.instantiate(capture.place.base_ty);
            if self.has_interior_borrow(ty.peel_refs()) {
                return Err("iterator capture with interior borrow".into());
            }
            if capture.is_by_ref() {
                continue;
            }
            // The terminal consumes this closure immediately. A moved
            // parameter cannot be read again, but a Copy capture needs
            // an independent slot, even if the callback mutates it.
            if matches!(ty.kind(), ty::Param(_))
                && capture.place.projections.is_empty()
                && !self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    ty,
                )
                && let hir::Node::Expr(parent) = self.tcx.parent_hir_node(closure_id)
                && let E::MethodCall(_, _, [_, callback], _) = parent.kind
                && callback.hir_id == closure_id
                && self.owned_fold_field(parent)
            {
                continue;
            }
            // FnMut parameters have a callable signature in Blood, not a
            // named type. An immutable non-Copy parameter cannot be copied or
            // reinitialized after the move capture, so the inlined callback
            // can use it directly with the same state.
            if let ty::Param(param) = ty.kind()
                && self.program.functions[&self.key].callables.contains_key(&param.index)
            {
                let root = capture.get_root_variable();
                let immutable_parameter = self
                    .tcx
                    .hir_body_owned_by(self.id.expect_local())
                    .params
                    .iter()
                    .any(|param| {
                        param.pat.hir_id == root
                            && matches!(
                                param.pat.kind,
                                PatKind::Binding(hir::BindingMode::NONE, _, _, None)
                            )
                    });
                if self.sole_callable_capture(capture) {
                    continue;
                }
                if immutable_parameter
                    && !self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        ty,
                    )
                {
                    continue;
                }
                return Err("owned iterator callback capture".into());
            }
            let key = capture.get_root_variable();
            if !capture.place.projections.is_empty() {
                // A single snapshot of the whole Copy record preserves all
                // projections, provided no other capture aliases that root.
                if !matches!(ty.kind(), ty::Adt(def, _) if def.is_struct())
                    || !self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        ty,
                    )
                    || self.tcx.closure_captures(closure.def_id).iter()
                        .filter(|other| other.get_root_variable() == key).count() != 1
                    || ty.walk().any(|arg| arg.as_type().is_some_and(|part| part.is_ref() || part.is_raw_ptr()))
                {
                    return Err("projected iterator capture by value".into());
                }
            }
            let source = outer
                .get(&key)
                .cloned()
                .unwrap_or_else(|| self.local_name(key));
            if ty.is_ref() && !self.program.types.cloneable_data(ty) {
                self.bindings.insert(key, source);
            } else {
                let name = self.unique_local(format!("baCapture{}_{i}", closure_id.local_id.as_u32()));
                setup.push(format!("let {name}: {} = {source}", self.ty(ty)?));
                self.bindings.insert(key, name);
            }
        }
        let mut locals = Vec::new();
        for (pattern, name) in bindings {
            // A by-value tuple accumulator is owned by this iteration.
            // Its bindings project disjoint fields until the next update.
            if let PatKind::Tuple(parts, _) = pattern.kind
                && body.params.first().is_some_and(|p| p.pat.hir_id == pattern.hir_id)
                && let hir::Node::Expr(parent) = self.tcx.parent_hir_node(closure_id)
                && self.owned_local_fold(parent)
                && self.check.pat_ty(pattern) == self.check.expr_ty(parent)
            {
                for (i, part) in parts.iter().enumerate() {
                    self.bind_pattern(part, &format!("{name}.{i}"), &mut locals)?;
                }
                continue;
            }
            // The closure consumes the pair constructed by the Enumerate loop.
            // A tuple type alone cannot prove that its payload is owned.
            if let PatKind::Tuple([index, value], _) = pattern.kind
                && let hir::Node::Expr(parent) = self.tcx.parent_hir_node(closure_id)
                && let E::MethodCall(_, receiver, [.., callback], _) = parent.kind
                && callback.hir_id == closure_id
                && ((self.iterator_method(parent, "find_map")
                    && (self.enumerated_cursor(receiver).is_some()
                        || self.check.type_dependent_def_id(parent.hir_id)
                            .and_then(|id| self.reverse_enumerated_cursor(id, receiver)).is_some()))
                    || (body.params.last().is_some_and(|p| p.pat.hir_id == pattern.hir_id)
                        && self.enumerated_fold(parent, receiver).is_some()))
            {
                self.bind_pattern(index, &format!("{name}.0"), &mut locals)?;
                self.bind_pattern(value, &format!("{name}.1"), &mut locals)?;
                continue;
            }
            self.bind_pattern(pattern, name, &mut locals)?;
        }
        let previous = self.in_closure;
        let previous_output = self.closure_output;
        self.in_closure = true;
        // Inlined iterator closures are pasted into the enclosing control
        // flow. A `return` there is not the nested Rust closure's return,
        // so only a real closure literal may use the closure output override.
        self.closure_output = None;
        let result = if let E::Block(closure_block, None) = body.value.kind
            && self.closure_has_guard_return(closure_block)
        {
            self.closure_guard_value_parts(closure_block.stmts, closure_block.expr)
        } else {
            self.expr(body.value)
        };
        self.in_closure = previous;
        self.closure_output = previous_output;
        self.bindings = outer;
        if locals.is_empty() {
            return result;
        }
        locals.push(result?);
        Ok(block(&locals))
    }

    // The split helpers already materialize owned strings. Only elide a
    // map that copies text and whose collect target is exactly Vec<String>.
    pub(super) fn text_copy_source(
        &self,
        iter: &'tcx Expr<'tcx>,
        output: Ty<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        if let ty::Adt(def, params) = output.kind()
            && self.tcx.is_diagnostic_item(sym::Vec, def.did())
            && params.type_at(0).ty_adt_def().is_some_and(|item| {
                self.tcx.is_lang_item(item.did(), crate::LangItem::String)
            })
            && let E::MethodCall(_, source, [f], _) = iter.kind
            && self.iterator_method(iter, "map")
            && matches!(self.text_callback(f), Some(TextCallback::Copy))
        {
            return Some(source);
        }
        None
    }

    // A block producing a function item can have setup effects even
    // though its type is the same as the bare function path.
    fn text_callback(&self, expr: &Expr<'tcx>) -> Option<TextCallback> {
        let E::Path(_) = expr.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(expr).kind() else {
            return None;
        };
        if id.is_local() {
            return None;
        }
        let tcx = self.tcx;
        let args = args.skip_binder();
        if self.str_method(id, "trim") {
            return Some(TextCallback::Trim);
        }
        if self.str_method(id, "len") {
            return Some(TextCallback::Len);
        }
        if self.str_method(id, "is_empty") {
            return Some(TextCallback::IsEmpty);
        }
        let string = |ty: Ty<'tcx>| {
            ty.ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
        };
        let method = tcx.item_name(id);
        if matches!(method.as_str(), "as_str" | "is_empty")
            && tcx.trait_of_assoc(id).is_none()
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| string(tcx.type_of(imp).skip_binder()))
        {
            return Some(if method.as_str() == "is_empty" {
                TextCallback::IsEmpty
            } else {
                TextCallback::Copy
            });
        }
        let copy = match method.as_str() {
            "from" => {
                tcx.trait_of_assoc(id)
                    .is_some_and(|tr| tcx.is_diagnostic_item(sym::From, tr))
                    && string(args.type_at(0))
                    && crate::types::shared_str(args.type_at(1))
            }
            "to_string" | "to_owned" => {
                tcx.crate_name(id.krate).as_str() == "alloc"
                    && matches!(
                        tcx.def_path_str(id).as_str(),
                        "std::string::ToString::to_string"
                            | "alloc::string::ToString::to_string"
                            | "std::borrow::ToOwned::to_owned"
                            | "alloc::borrow::ToOwned::to_owned"
                    )
                    && (args.type_at(0).is_str() || string(args.type_at(0)))
            }
            _ => false,
        };
        copy.then_some(TextCallback::Copy)
    }

    pub(super) fn callback(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        names: &[&str],
        allow_shared: bool,
    ) -> Code {
        // A concrete shared snapshot can select the same local instance as
        // a direct call. Keep the actual reference in the key for dispatch.
        let key = if args.iter().all(|arg| arg.as_region().is_some()) {
            Key::original(id)
        } else {
            if !allow_shared || !id.is_local() || args.has_escaping_bound_vars()
                || args.has_non_region_param() || self.tcx.trait_of_assoc(id).is_some()
                || !matches!(args.as_slice(), [arg] if arg.as_type()
                    .is_some_and(|ty| self.program.types.snapshot_ref(ty)))
                || track_caller(self.tcx, id)
            {
                return Err("unsupported function callback".into());
            }
            let key = self.call_key(id, args)?;
            if key.is_original() || key.is_partial() {
                return Err("unspecialized function callback".into());
            }
            key
        };
        let sig = normalized_signature(self.tcx, key)?;
        // An iterator's item is available for the call, but a borrow of it
        // must not escape the iteration. Exclude interior mutation as well.
        // Workspace exports have already passed the portability checks.
        // A shared str from such a function is returned as owned Blood text.
        let exported_text = self.program.types.imported_functions.contains(&id)
            && crate::types::shared_str(sig.output());
        let shared = allow_shared && (!self.program.types.borrowed(sig.output()) || exported_text);
        if self.tcx.trait_of_assoc(id).is_some()
            || (!key.is_original() && !shared)
            || sig.inputs().len() != names.len()
            || !sig.inputs().iter().all(|ty| {
                (ty.is_primitive() && !wide_int(*ty))
                    || (shared && self.program.types.snapshot_ref(*ty))
                    // Rust passing a Copy argument already duplicates it. A
                    // represented owned copy is therefore exact for composite
                    // Copy data such as size hints, not only for primitives.
                    || (self.program.types.is_copy(*ty)
                        && !self.program.types.borrowed(*ty)
                        && !wide_int(*ty))
            })
            || result_parts(self.tcx, sig.output()).is_some()
        {
            return Err("unsupported function callback".into());
        }
        let Some(function) = self.program.functions.get(&key) else {
            if !key.is_original() && self.program.functions.contains_key(&Key::original(id)) {
                self.request = Some(key);
            }
            return Err("function callback".into());
        };
        if !function.effects.mutable.is_empty() || function.loan_projection.is_some()
            || (!key.is_original() && (!function.owned.is_empty()
                || function.caller_context.is_some() || !function.effects.needs.is_empty()
                || !function.effects.fails.is_empty()))
        {
            return Err("unsupported function callback".into());
        }
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![None; names.len()],
        });
        Ok(format!("{}({})", function.name, names.join(", ")))
    }

    // Splitting has no side effects, so collecting the pieces first is exact.
    fn text_parts(
        &mut self,
        id: rustc_span::def_id::DefId,
        recv: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let owner = self.check.expr_ty_adjusted(recv).peel_refs();
        // Walking the components of a path is pure too.
        if args.is_empty()
            && self.tcx.item_name(id).as_str() == "iter"
            && !id.is_local()
            && owner.ty_adt_def().is_some_and(|def| crate::types::is_std_path(self.tcx, def.did()))
            && self.tcx.impl_of_assoc(id).is_some_and(|imp| self.tcx.type_of(imp).skip_binder() == owner)
            && self.tcx.sess.target.options.families.iter().any(|family| family == "unix" || family == "windows")
            && let Some(os_str) = self.tcx.impl_of_assoc(id).and_then(|imp| {
                self.tcx.associated_items(imp).in_definition_order()
                    .find(|item| item.name().as_str() == "as_os_str")
            })
        {
            let n = recv.hir_id.local_id.as_u32();
            let raw = self.unique_local(format!("baRawParts{n}"));
            let part = self.unique_local(format!("baPart{n}"));
            let parts = self.unique_local(format!("baParts{n}"));
            let item = self.ty(self.tcx.fn_sig(os_str.def_id).skip_binder().output().skip_binder().peel_refs())?;
            let helper = if self.tcx.sess.target.options.families.iter().any(|family| family == "windows") {
                "baWinPathParts"
            } else {
                "baUnixPathParts"
            };
            self.helper(helper);
            setup.push(format!("let {raw} = {helper}(({}).encoded[..])", self.expr(recv)?));
            setup.push(format!("let {parts}: Vec<{item}> = []"));
            setup.push(format!("for {part} in {raw} {{ {parts}.push({item} {{ encoded: {part}.clone() }}) }}"));
            return Ok(Some(parts));
        }
        if !owner.is_str()
            || self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(id).is_some()
        {
            return Ok(None);
        }
        let name = self.tcx.item_name(id);
        let (helper, set) = match (name.as_str(), args) {
            ("split_whitespace", []) => ("baSplitWhitespace", None),
            ("lines", []) if self.str_method(id, "lines") => ("baLines", None),
            ("split_inclusive", [by])
                if let ty::FnDef(fun, _) = *self.check.expr_ty(by).kind()
                    && self
                        .tcx
                        .def_path_str(fun)
                        .ends_with("char::methods::<impl char>::is_whitespace") =>
            {
                ("baSplitAfterWhitespace", None)
            }
            ("split", [by])
                if let E::Lit(lit) = by.kind
                    && match lit.node {
                        rustc_ast::LitKind::Char(_) => true,
                        rustc_ast::LitKind::Str(text, _) => !text.is_empty(),
                        _ => false,
                    } =>
            {
                let n = recv.hir_id.local_id.as_u32();
                let parts = self.unique_local(format!("baParts{n}"));
                let by = self.text_pattern(by)?.ok_or("split pattern")?;
                self.program
                    .types
                    .helpers
                    .borrow_mut()
                    .insert("baSplit".to_owned());
                let mut text = self.expr(recv)?;
                if !self.steady_text(recv) {
                    let copy = self.unique_local(format!("baPartsText{n}"));
                    setup.push(format!("let {copy}: str = ({text}).clone()"));
                    text = copy;
                }
                setup.push(format!("let {parts} = baSplit({text}, {by})"));
                return Ok(Some(parts));
            }
            ("encode_utf16", []) => ("baUtf16", None),
            ("match_indices", [by])
                if let E::Array(chars) = by.kind
                    && chars.iter().all(|c| self.check.expr_ty(c).is_char()) =>
            {
                ("baMatchChars", Some(by))
            }
            _ => return Ok(None),
        };
        let n = recv.hir_id.local_id.as_u32();
        let parts = self.unique_local(format!("baParts{n}"));
        let text = self.expr(recv)?;
        let call = match set {
            Some(set) => {
                let ty = self.ty(self.check.expr_ty(set))?;
                let copy = self.unique_local(format!("baOwned{n}"));
                let chars = self.unique_local(format!("baSet{n}"));
                setup.push(format!("let {copy}: str = ({text}).clone()"));
                setup.push(format!("let {chars}: {ty} = {}", self.expr(set)?));
                format!("{helper}({copy}, {chars})")
            }
            None => format!("{helper}({text})"),
        };
        self.program
            .types
            .helpers
            .borrow_mut()
            .insert(helper.to_owned());
        setup.push(format!("let {parts} = {call}"));
        Ok(Some(parts))
    }

    // Binary-search a sorted sequence with the same branchless midpoint
    // update as the standard library. The ordering is restricted to the
    // native order, so comparisons have no observable user effects and only
    // the deterministic resulting index matters.
    pub(super) fn binary_search(
        &mut self,
        e: &'tcx Expr<'tcx>,
        slice: &'tcx Expr<'tcx>,
        needle: &'tcx Expr<'tcx>,
    ) -> Code {
        let element = match self.check.expr_ty(slice).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                args.type_at(0)
            }
            _ => return Err("binary search receiver".into()),
        };
        if wide_int(element) || !self.blood_ordered(element) {
            return Err("binary search element".into());
        }
        let mut lines = Vec::new();
        let source = self.collection(slice, true, &mut lines)?;
        let n = e.hir_id.local_id.as_u32();
        let [target, size, base, half, mid] = ["baSearch", "baSize", "baBase", "baHalf", "baMid"]
            .map(|name| self.unique_local(format!("{name}{n}")));
        let element_ty = self.ty(element)?;
        self.std_results.insert(e.hir_id);
        lines.push(format!("let {target}: {element_ty} = {}", self.expr(needle)?));
        lines.push(format!("let {size}: u64 = {source}.len()"));
        let result_ty = self.ty(self.check.expr_ty(e))?;
        let found = block(&[
            format!("let {base}: u64 = 0"),
            format!(
                "while {size} > 1 {}",
                block(&[
                    format!("let {half}: u64 = {size} / 2"),
                    format!("let {mid}: u64 = {base} + {half}"),
                    format!("if !({source}[{mid}] > {target}) {{ {base} = {mid} }}"),
                    format!("{size} = {size} - {half}"),
                ])
            ),
            format!(
                "if {source}[{base}] == {target} {{ {result_ty}.Ok({base}) }} else {{ {result_ty}.Err({base} + (if {source}[{base}] < {target} {{ 1u64 }} else {{ 0u64 }})) }}"
            ),
        ]);
        lines.push(format!(
            "if {size} == 0 {{ {result_ty}.Err(0u64) }} else {found}"
        ));
        Ok(block(&lines))
    }

    // Probe the same elements as the standard library, so a slice that is not
    // partitioned gives the same index and a predicate runs as many times.
    pub(super) fn partition_point(
        &mut self,
        e: &'tcx Expr<'tcx>,
        slice: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Code {
        let mut lines = Vec::new();
        let source = self.collection(slice, true, &mut lines)?;
        let n = e.hir_id.local_id.as_u32();
        let [size, base, half, mid] = ["baSize", "baBase", "baHalf", "baMid"]
            .map(|name| self.unique_local(format!("{name}{n}")));
        let test = self.iterator_callback(predicate, &[&format!("{source}[{mid}]")], &mut lines)?;
        lines.push(format!("let {size}: u64 = {source}.len()"));
        lines.push(format!("let {base}: u64 = 0"));
        lines.push(format!(
            "while {size} > 0 {}",
            block(&[
                format!("let {half}: u64 = {size} / 2"),
                format!("let {mid}: u64 = {base} + {half}"),
                format!(
                    "if {test} {{
    {base} = {mid} + (if {size} == 1 {{ 1 }} else {{ 0 }})
}}"
                ),
                format!("{size} = if {size} == 1 {{ 0 }} else {{ {size} - {half} }}"),
            ])
        ));
        lines.push(base);
        Ok(block(&lines))
    }

    // Search a half-open integer range from its end.
    fn reverse_find(
        &mut self,
        e: &'tcx Expr<'tcx>,
        range: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Code {
        let mut lines = Vec::new();
        let Some((start, end, false)) = self.range_bounds(range, &mut lines)? else {
            return Err("rfind source".into());
        };
        let n = e.hir_id.local_id.as_u32();
        let found = self.unique_local(format!("baFound{n}"));
        let item = self.unique_local(format!("baItem{n}"));
        let test = self.iterator_callback(predicate, &[&item], &mut lines)?;
        lines.push(format!(
            "let {found}: {} = .None",
            self.ty(self.check.expr_ty(e))?
        ));
        lines.push(format!(
            "while {end} > {start} {}",
            block(&[
                format!("{end} -= 1"),
                format!("let {item} = {end}"),
                format!("if {test} {{\n    {found} = .Some({item})\n    break\n}}"),
            ])
        ));
        lines.push(found);
        Ok(block(&lines))
    }

    pub(super) fn range_contains(
        &mut self,
        range: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty = self.check.expr_ty(value).peel_refs();
        if !ty.is_primitive() || wide_int(ty) {
            return Err("range contains value".into());
        }
        let mut lines = Vec::new();
        let (start, end, inclusive) = self
            .range_bounds(range, &mut lines)?
            .ok_or("range contains source")?;
        let name = self.unique_local(format!("baValue{}", value.hir_id.local_id.as_u32()));
        lines.push(format!(
            "let {name}: {} = {}",
            self.ty(ty)?,
            self.expr(value)?
        ));
        let op = if inclusive { "<=" } else { "<" };
        lines.push(format!("{start} <= {name} && {name} {op} {end}"));
        Ok(block(&lines))
    }

    fn captures_by_value(&self, args: &[Expr<'tcx>]) -> bool {
        args.iter().any(|arg| {
            matches!(arg.kind, E::Closure(c) if self.tcx.closure_captures(c.def_id)
                .iter().any(|capture| !capture.is_by_ref()))
        })
    }

    pub(super) fn range_full(&self, x: &'tcx Expr<'tcx>) -> bool {
        let E::Struct(path, [], hir::StructTailExpr::None) = x.kind else {
            return false;
        };
        let Some(id) = self.check.qpath_res(path, x.hir_id).opt_def_id() else {
            return false;
        };
        self.tcx.is_lang_item(id, crate::LangItem::RangeFull)
    }

    pub(super) fn slice_source(&mut self, x: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let mut base = x;
        while let E::AddrOf(_, _, inner) = base.kind {
            base = inner;
        }
        if let E::Index(source, index, _) = base.kind {
            if self.range_full(index) {
                return Ok(Some(format!("{}[..]", self.expr(source)?)));
            }
            if self.partial_range(index) {
                return self.partial_slice(source, index).map(Some);
            }
        }
        Ok(None)
    }

    pub(super) fn collection(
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
        if let Some(view) = self.byte_text_view(recv)? {
            return Ok(view);
        }
        let ty = self.check.expr_ty(recv);
        let borrowed = self.check.expr_ty_adjusted(recv).is_ref();
        if let E::AddrOf(_, hir::Mutability::Not, table) = recv.kind
            && let E::Path(ref path) = table.kind
            && matches!(self.check.qpath_res(path, table.hir_id),
                Res::Def(DefKind::Const | DefKind::Static { .. }, _))
            && let Some(storage) = self.owned_table_type(self.check.expr_ty(table))?
        {
            let name = self.unique_local(format!("baTable{}", table.hir_id.local_id.as_u32()));
            setup.push(format!("let {name}: {storage} = {}", self.expr(table)?));
            return Ok(name);
        }
        // A plain loop can evaluate its borrow directly, even for adj[v].
        // Iterating an owned Copy array still needs an independent snapshot.
        // Give literal elements (including tuple fields) a typed slot.
        if !before_args && (borrowed || !ty.is_array()) && !matches!(recv.kind, E::Array(_)) {
            return self.expr(recv);
        }
        if borrowed && (ty.is_ref() || recv.is_syntactic_place_expr()) {
            // A slice already carries its base and bounds. Bind it once before
            // later arguments instead of re-evaluating an index expression.
            if before_args
                && ty.peel_refs().is_slice()
                && let Some(value) = self.slice_source(recv)?
            {
                let name = format!("baSource{}", recv.hir_id.local_id.as_u32());
                setup.push(format!("let {name}: {} = {value}", self.ty(ty)?));
                return Ok(name);
            }
            // Keep a borrow of the same storage. An index or computed reference
            // could select a different place after evaluating later arguments.
            let mut base = recv;
            while let E::Field(x, _) | E::AddrOf(_, _, x) | E::Unary(UnOp::Deref, x) = base.kind {
                base = x;
            }
            if !matches!(base.kind, E::Path(_)) {
                if !before_args {
                    return Err("computed borrow in iterator source".into());
                }
                let peeled = ty.peel_refs();
                let element = match peeled.kind() {
                    ty::Slice(element) | ty::Array(element, _) => Some(*element),
                    ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                        Some(args.type_at(0))
                    }
                    _ => None,
                };
                let Some(element) = element else {
                    return Err("computed borrow in iterator source".into());
                };
                if !self.plain_copy_data(element) && !matches!(element.kind(), ty::Param(_)) {
                    return Err("computed borrow element".into());
                }
                let name = format!("baSource{}", recv.hir_id.local_id.as_u32());
                // A returned shared slice already carries its bounds and
                // provenance. Re-slicing it makes Blood treat a copied
                // generic element as a borrow of the view temporary.
                let view = if matches!(ty.kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_slice()) {
                    ""
                } else {
                    "[..]"
                };
                setup.push(format!(
                    "let {name}: [{}] = {}{view}",
                    self.ty(element)?,
                    self.expr(recv)?
                ));
                return Ok(name);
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
        let declared = if let Some(index) = self.owned_array_input(recv) {
            self.program.functions[&self.key].params[index].1.clone()
        } else {
            self.ty(ty)?
        };
        setup.push(format!("let {name}: {declared} = {value}"));
        Ok(name)
    }

    // A slice iterator reached through Deref/DerefMut can be indexed directly
    // when the implementation is proven to borrow one whole Vec field.
    // The receiver expression itself carries the overloaded adjustment, so
    // use the unadjusted local place rather than the normal expression
    // lowering that must otherwise reject the user-defined dereference.
    fn whole_vec_deref_place(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        mutable: bool,
    ) -> Result<Option<String>, String> {
        let owner_ty = self.check.expr_ty(expr).peel_refs();
        let Some(field) = self.deref_vec_field(owner_ty, mutable) else {
            return Ok(None);
        };
        let owner = if let E::Path(ref path) = expr.kind {
            if self.place_root(expr).is_none()
                || self.check.expr_ty(expr).is_ref() && !self.fixed_local(expr)
            {
                return Ok(None);
            }
            Some(self.path(expr, path)?)
        } else {
            self.exclusive_place(expr, setup)?
        };
        let Some(owner) = owner else {
            return Ok(None);
        };
        Ok(Some(format!("{owner}.{field}")))
    }

    fn mutable_iteration_place(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        index: &str,
    ) -> Result<Option<(String, String)>, String> {
        if matches!(expr.kind, E::Path(_))
            && let Some(view) = self.mutable_array_chunk_local(expr)
        {
            let chunk_start = view.start();
            let access = format!("{}[({chunk_start}) + {index}]", view.source);
            return Ok(Some((access, view.width.to_string())));
        }
        if matches!(expr.kind, E::Path(_))
            && let Some(chunk) = self.mutable_slice_chunk(expr)
        {
            // An exact-chunk window iterates its width elements write-through
            // the backing slice, offset by the current row start.
            let chunk_start = chunk.start();
            let access = format!("{}[({chunk_start}) + {index}]", chunk.source);
            return Ok(Some((access, chunk.width.clone())));
        }
        // Sibling windows share an owner. Use the checked offsets directly
        // to avoid borrowing the whole buffer twice in the generated loop.
        if matches!(expr.kind, E::Path(_))
            && let Some(alias) = self.mutable_range_alias(expr)
        {
            let access = format!("{}[{} + {index}]", alias.base, alias.start);
            return Ok(Some((access, alias.length())));
        }
        // A local accessor returning exactly &mut self.array can lend that
        // field to an indexed loop. Keep the writes on the original owner.
        if let E::MethodCall(_, receiver, [], _) = expr.kind
            && let ty::Ref(_, slice, hir::Mutability::Mut) = *self.check.expr_ty(expr).kind()
            && matches!(slice.kind(), ty::Slice(item) if item.is_primitive() && !wide_int(*item))
            && let ty::Adt(def, _) = *self.check.expr_ty(receiver).kind()
            && def.is_struct() && def.did().is_local() && self.program.types.names.contains_key(&def.did())
            && self.expr_local(receiver).is_some()
            && crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
            && let Some(method) = self.check.type_dependent_def_id(expr.hir_id)
            && let (target, _) = self.resolved(method, self.check.node_args(expr.hir_id))
            && target.as_local().is_some_and(|id| self.tcx.hir_maybe_body_owned_by(id).is_some())
            && let Some(field) = crate::program::projected_slice_field(self.tcx, target)
            && let Some(base) = self.exclusive_place(receiver, setup)?
        {
            let place = format!("{base}.{field}");
            return Ok(Some((format!("{place}[{index}]"), format!("{place}.len()"))));
        }
        // Method resolution may reach slice::iter_mut through an overloaded
        // DerefMut. Write through the backing Vec field instead of invoking
        // the overload in the generated iteration place.
        if let Some(place) = self.whole_vec_deref_place(expr, setup, true)? {
            return Ok(Some((format!("{place}[{index}]"), format!("{place}.len()"))));
        }
        let place = if self.contains_partial_slice(expr) {
            self.mutable_subslice_view(expr, setup)?
                .ok_or("mutable iteration over partial slice")?
        } else if let Some(place) = self.exclusive_place(expr, setup)? {
            place
        } else {
            return Ok(None);
        };
        Ok(Some((format!("{place}[{index}]"), format!("{place}.len()"))))
    }

    fn owned_array_input(&self, expr: &Expr<'tcx>) -> Option<usize> {
        self.owned_arrays.get(&self.expr_local(expr)?).copied()
    }

    pub(super) fn direct_chars_receiver<'a>(&self, x: &'a Expr<'tcx>) -> Option<&'a Expr<'tcx>> {
        let E::MethodCall(_, recv, [], _) = x.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(x.hir_id)?;
        if self.tcx.item_name(id).as_str() != "chars"
            || id.is_local()
            || self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.trait_of_assoc(id).is_some()
        {
            return None;
        }
        let ty = self.check.expr_ty(recv).peel_refs();
        (ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String)))
        .then_some(recv)
    }

    fn pure_snapshot_callback(&mut self, arg: &'tcx Expr<'tcx>) -> bool {
        let callback_expr = match arg.kind {
            E::Path(ref path)
                if let Res::Local(path_key) = self.check.qpath_res(path, arg.hir_id)
                    && let Some(&local) = self.local_closures.get(&path_key) =>
            {
                local
            }
            _ => arg,
        };
        let E::Closure(closure) = callback_expr.kind else {
            return false;
        };
        if !self.tcx.closure_captures(closure.def_id).is_empty()
            || !self.pure_total_predicate(arg)
        {
            return false;
        }
        let body = self.tcx.hir_body(closure.body);
        struct Scan<'a, 'tcx> {
            tcx: ty::TyCtxt<'tcx>,
            check: &'a ty::TypeckResults<'tcx>,
            stable: bool,
        }
        impl<'v, 'tcx> Visitor<'v> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'v Expr<'v>) {
                if let E::Path(ref path) = expr.kind {
                    let stable = match self.check.qpath_res(path, expr.hir_id) {
                        Res::Local(_) => true,
                        Res::Def(hir::def::DefKind::Const | hir::def::DefKind::AssocConst, _) => true,
                        Res::Def(hir::def::DefKind::Static { .. }, id) => {
                            !self.tcx.is_mutable_static(id)
                        }
                        _ => false,
                    };
                    self.stable &= stable;
                }
                if self.stable {
                    hir::intravisit::walk_expr(self, expr);
                }
            }
        }
        let mut scan = Scan {
            tcx: self.tcx,
            check: &self.check,
            stable: true,
        };
        scan.visit_expr(body.value);
        scan.stable
    }

    // A chain of captureless pure map/filter adapters over str::chars is a
    // finite immutable sequence. Materializing it once is observably identical
    // to lazy production because the predicates/transformations are total and
    // cannot depend on mutable state. The representation is the standard
    // vector plus half-open cursor also used for shared slice snapshots.
    pub(super) fn pure_chars_snapshot_chain(&mut self, init: &'tcx Expr<'tcx>) -> bool {
        let mut cursor = init;
        loop {
            if let E::MethodCall(_, recv, [callback], _) = cursor.kind
                && (self.iterator_method(cursor, "map") || self.iterator_method(cursor, "filter"))
            {
                if !self.pure_snapshot_callback(callback) {
                    return false;
                }
                cursor = recv;
                continue;
            }
            break;
        }
        self.direct_chars_receiver(cursor).is_some()
    }

    pub(super) fn chars_snapshot(
        &mut self,
        init: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        if !self.pure_chars_snapshot_chain(init) {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Some(element) = recv_item(self.tcx, env, self.check.expr_ty(init)) else {
            return Ok(None);
        };
        if !((element.is_bool() || element.is_char() || element.is_numeric()) && !wide_int(element))
        {
            return Ok(None);
        }
        let element_blood = self.ty(element)?;
        let n = init.hir_id.local_id.as_u32();
        let binder = self.unique_local(format!("baSnapshotItem{n}"));
        let data = self.unique_local(format!("baSnapshotData{n}"));
        let len = self.unique_local(format!("baSnapshotLen{n}"));
        let mut item = binder.clone();
        let mut setup = Vec::new();
        let mut steps = Vec::new();
        let (source, _) = self.pipeline(init, false, &mut setup, &mut steps, &mut item)?;
        self.seal_positions(&source, &mut steps);
        steps.push(format!("{data}.push({item})"));
        setup.push(format!("let {data}: Vec<{element_blood}> = []"));
        setup.push(format!("for {binder} in {source} {}", block(&steps)));
        setup.push(format!("let {len}: u64 = {data}.len()"));
        setup.push(format!("({data}, (0u64, {len}))"));
        Ok(Some((
            format!("(Vec<{element_blood}>, (u64, u64))"),
            block(&setup),
        )))
    }

    // Destructuring independent character cursors preserves tuple evaluation
    // order. Materialize every cursor only when all elements are representable;
    // a partial destructuring would change the order and ownership semantics.
    pub(super) fn tuple_chars_snapshots(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let (PatKind::Tuple(fields, rest), E::Tup(items)) = (pat.kind, init.kind) else {
            return Ok(false);
        };
        if rest.as_opt_usize().is_some() || fields.len() != items.len() || fields.is_empty() {
            return Ok(false);
        }
        let mut snapshots = Vec::new();
        for (field, item) in fields.iter().zip(items) {
            let PatKind::Binding(hir::BindingMode::MUT, key, _, None) = field.kind else {
                return Ok(false);
            };
            let Some((snapshot_ty, snapshot)) = self.chars_snapshot(item)? else {
                return Ok(false);
            };
            snapshots.push((key, snapshot_ty, snapshot));
        }
        for (key, snapshot_ty, snapshot) in snapshots {
            lines.push(format!(
                "let {}: {snapshot_ty} = {snapshot}",
                self.local_name(key)
            ));
            self.chars_snapshots.insert(key);
        }
        Ok(true)
    }

    fn chars_snapshot_terminal(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !matches!(name, "next" | "next_back") || !args.is_empty() {
            return Ok(None);
        }
        if !self.expr_local(recv).is_some_and(|key| self.chars_snapshots.contains(&key)) {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Some(element) = recv_item(self.tcx, env, self.check.expr_ty(recv)) else {
            return Ok(None);
        };
        if !matches!(
            self.check.expr_ty_adjusted(recv).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) {
            return Ok(None);
        }
        let n = recv.hir_id.local_id.as_u32();
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(recv, &mut lines)? else {
            return Ok(None);
        };
        let start = format!("{place}.1.0");
        let end = format!("{place}.1.1");
        let data = format!("{place}.0");
        let item = self.ty(element)?;
        let value = self.unique_local(format!("baCharsValue{n}"));
        let result = if name == "next" {
            format!(
                "if {start} >= {end} {{ Option<{item}>.None }} else {{ let {value}: {item} = ({data})[{start}]
    {start} += 1
    Option<{item}>.Some({value}) }}"
            )
        } else {
            format!(
                "if {start} >= {end} {{ Option<{item}>.None }} else {{ {end} -= 1
    let {value}: {item} = ({data})[{end}]
    Option<{item}>.Some({value}) }}"
            )
        };
        lines.push(result);
        Ok(Some(block(&lines)))
    }

    pub(super) fn repeat_value(&self, call: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if let E::Call(fun, [value]) = call.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && !id.is_local()
            && self.tcx.crate_name(id.krate).as_str() == "core"
            && matches!(
                self.tcx.def_path_str(id).as_str(),
                "core::iter::repeat" | "std::iter::repeat"
            )
        {
            return Some(value);
        }
        None
    }

    // A repeated shared scalar after a slice makes the right side of a zip
    // inexhaustible. Capture both operands in order, including the fallback
    // even when the left iterator is empty.
    fn padded_zip_item(
        &mut self,
        other: &'tcx Expr<'tcx>,
        ordinal: &str,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        if let E::MethodCall(_, prefix, [tail], _) = other.kind
            && self.iterator_method(other, "chain")
            && let E::MethodCall(_, data, [], _) = prefix.kind
            && let Some(id) = self.check.type_dependent_def_id(prefix.hir_id)
            && self.inherent_slice_method(id, &["iter"])
            && let ty::Slice(element) = *self.check.expr_ty(data).peel_refs().kind()
            && element.is_primitive()
            && !wide_int(element)
            && let Some(value) = self.repeat_value(tail)
            && let ty::Ref(_, inner, hir::Mutability::Not) = *self.check.expr_ty(value).kind()
            && inner == element
            && self.check.expr_adjustments(value).is_empty()
        {
            let source = self.collection(data, true, setup)?;
            let default = self.unique_local("baZipDefault".into());
            setup.push(format!(
                "let {default}: {} = {}",
                self.ty(element)?,
                self.expr(value)?
            ));
            return Ok(Some(format!(
                "if {ordinal} < {source}.len() {{ {source}[{ordinal}] }} else {{ {default} }}"
            )));
        }
        Ok(None)
    }

    fn chain_slice(&self, source: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let E::MethodCall(_, place, [], _) = source.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(source.hir_id)?;
        let item = self.program.types.slice_iter_element(self.check.expr_ty(source))?;
        let owner = self.check.expr_ty(place).peel_refs();
        if !self.inherent_slice_method(id, &["iter"])
            || !self.local_field_place(place)
            || !(matches!(*owner.kind(), ty::Slice(t) | ty::Array(t, _) if t == item)
                || matches!(owner.kind(), ty::Adt(_, args)
                    if self.program.types.vec_element(owner) == Some(item)
                        && self.program.types.global_allocator(args)))
        {
            return None;
        }
        Some((place, item))
    }

    // Only turn shared items into values at copied() or a by-value &pattern.
    // Advance each cursor on demand. In particular a short circuit need never
    // touch the tail, and neither index has to hold the sum of both lengths.
    fn copied_chain(
        &mut self,
        source: &'tcx Expr<'tcx>,
        copy_pattern: bool,
        setup: &mut Vec<String>,
    ) -> Result<Option<(String, Ty<'tcx>)>, String> {
        let copied = |expr: &'tcx Expr<'tcx>| match expr.kind {
            E::MethodCall(_, iter, [], _) if self.iterator_method(expr, "copied") => Some(iter),
            _ => None,
        };
        let (chain, by_ref) = if let Some(chain) = copied(source) {
            (chain, true)
        } else {
            (source, copy_pattern)
        };
        let E::MethodCall(_, left, [right], _) = chain.kind else {
            return Ok(None);
        };
        if !self.iterator_method(chain, "chain") {
            return Ok(None);
        }
        let right_iter = if by_ref { Some(right) } else { copied(right) };
        let Some((tail, item)) = right_iter.and_then(|iter| self.chain_slice(iter)) else {
            return Ok(None);
        };
        if !self.closed_copy(item)
            || item.is_ref()
            || !(matches!(item.kind(), ty::Param(_))
                || self.program.types.snapshot_cloneable_data(item))
        {
            return Ok(None);
        }
        let n = chain.hir_id.local_id.as_u32();
        let left_iter = if by_ref { Some(left) } else { copied(left) };
        let (head, singleton) = if let Some((head, element)) = left_iter.and_then(|iter| self.chain_slice(iter))
            && element == item
        {
            (head, false)
        } else if !by_ref
            && let E::Call(fun, [value]) = left.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && crate::types::iter_export(self.tcx, "once") == Some(id)
            && self.check.expr_ty(value) == item
            && self.check.expr_adjustments(value).is_empty()
        {
            (value, true)
        } else {
            return Ok(None);
        };
        let witness = matches!(item.kind(), ty::Param(_))
            .then(|| self.copy_witness(item))
            .transpose()?;
        let element = self.ty(item)?;
        let mut arms = Vec::new();
        for (side, place) in [head, tail].into_iter().enumerate() {
            let index = self.unique_local(format!("baChainAt{n}_{side}"));
            setup.push(format!("let {index}: u64 = 0"));
            let data = self.expr(place)?;
            let (len, read) = if side == 0 && singleton {
                // once(value) evaluates value before taking the second borrow.
                let first = self.unique_local(format!("baChainHead{n}"));
                setup.push(format!("let {first}: {element} = {data}"));
                ("1".into(), first)
            } else {
                (format!("{data}.len()"), format!("{data}[{index}]"))
            };
            let copy = match &witness {
                Some(witness) => format!("{witness}.copy_value({read})"),
                None => read,
            };
            let value = self.unique_local(format!("baChainValue{n}_{side}"));
            let advance = block(&[
                format!("let {value}: {element} = {copy}"),
                format!("{index} += 1"),
                format!("Option<{element}>.Some({value})"),
            ]);
            arms.push(format!("if {index} < {len} {advance}"));
        }
        let next = format!("{} else {{ Option<{element}>.None }}", arms.join(" else "));
        Ok(Some((next, item)))
    }

    fn direct_chain(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        other: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Code {
        let mut left = recv;
        let mut limit = None;
        if let E::MethodCall(_, inner, args, _) = recv.kind
            && let Some(id) = self.check.type_dependent_def_id(recv.hir_id)
            && self.tcx.item_name(id).as_str() == "take"
            && let [count] = args
        {
            left = inner;
            limit = Some(count);
        }
        let (Some(left_text), Some(right_text)) = (
            self.direct_chars_receiver(left),
            self.direct_chars_receiver(other),
        ) else {
            return Err("chain source".into());
        };
        if !matches!(left_text.kind, E::Path(_) | E::Lit(_))
            || !matches!(right_text.kind, E::Path(_) | E::Lit(_))
        {
            return Err("effectful chain text".into());
        }
        let n = recv.hir_id.local_id.as_u32();
        let left_name = self.unique_local(format!("baChainLeft{n}"));
        let right_name = self.unique_local(format!("baChainRight{n}"));
        let combined = self.unique_local(format!("baChained{n}"));
        setup.push(format!("let {left_name}: str = {}", self.expr(left_text)?));
        let remaining = self.unique_local(format!("baChainRemaining{n}"));
        if let Some(count) = limit {
            setup.push(format!("let {remaining}: u64 = {}", self.expr(count)?));
        }
        setup.push(format!(
            "let {right_name}: str = {}",
            self.expr(right_text)?
        ));
        setup.push(format!("let {combined}: Vec<u32> = []"));
        for (text, bounded) in [(left_name, limit.is_some()), (right_name, false)] {
            let scalar = format!("baChainScalar{n}{}", usize::from(bounded));
            let mut lines = Vec::new();
            if bounded {
                lines.push(format!("if {remaining} == 0 {{ break }}"));
            }
            lines.push(format!(
                "let {scalar}: u32 = baChainChar{n}{}",
                usize::from(bounded)
            ));
            lines.push(format!("{combined}.push({scalar})"));
            if bounded {
                lines.push(format!("{remaining} -= 1"));
            }
            setup.push(format!(
                "for baChainChar{n}{} in std.text.chars({text}) {}",
                usize::from(bounded),
                block(&lines)
            ));
        }
        Ok(combined)
    }

    // Only the standard collection iteration methods have the direct vector
    // order modeled here. A same-named local trait method remains user code.
    fn standard_collection_iter_method(&self, id: DefId, op: &str) -> bool {
        if id.is_local() {
            return false;
        }
        if op == "into_iter" {
            return self
                .tcx
                .is_lang_item(id, crate::LangItem::IntoIterIntoIter);
        }
        if !matches!(op, "iter" | "iter_mut") || self.tcx.trait_of_assoc(id).is_some() {
            return false;
        }
        let Some(imp) = self.tcx.impl_of_assoc(id) else {
            return false;
        };
        let owner = self.tcx.type_of(imp).skip_binder();
        owner.is_slice()
            || owner.ty_adt_def().is_some_and(|def| {
                self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    || self
                        .tcx
                        .is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                    || self
                        .tcx
                        .is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did())
            })
    }

    fn order_local_source(&self, mut x: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if let E::Path(ref path) = x.kind
            && let Res::Local(key) = self.check.qpath_res(path, x.hir_id)
            && let Some(init) = self.lazy_iterators.get(&key)
        {
            x = init;
        }
        loop {
            let E::MethodCall(_, recv, _, _) = x.kind else {
                break;
            };
            let Some(id) = self.check.type_dependent_def_id(x.hir_id) else {
                break;
            };
            let op = self.tcx.item_name(id);
            if !self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
                || !matches!(op.as_str(), "map" | "filter" | "copied" | "cloned")
            {
                break;
            }
            x = recv;
        }
        if matches!(
            self.check.expr_ty(x).kind(),
            ty::Adt(def, _)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                    || self.tcx.is_lang_item(def.did(), crate::LangItem::RangeInclusiveStruct)
        ) || self.direct_chars_receiver(x).is_some()
        {
            return Some(x);
        }
        if let E::MethodCall(_, recv, [], _) = x.kind
            && let Some(id) = self.check.type_dependent_def_id(x.hir_id)
            && matches!(self.tcx.item_name(id).as_str(), "iter" | "into_iter")
            && self.standard_collection_iter_method(id, self.tcx.item_name(id).as_str())
        {
            let ty = self.check.expr_ty(recv).peel_refs();
            let direct = (ty.is_array()
                || ty.is_slice()
                || ty
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
                || matches!(ty.kind(), ty::Adt(def, params)
                    if (self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                        || self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did()))
                        && self.plain_copy_data(params.type_at(0))))
                && !matches!(
                    self.check.expr_ty_adjusted(recv).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                );
            return direct.then_some(x);
        }
        None
    }

    // Positional adapters over a grouped slice can be folded into the index
    // arithmetic. The token is only materialized if the chain reaches a
    // terminal without an intervening effectful or data-dependent adapter.
    pub(super) fn seal_positions(&mut self, source: &str, steps: &mut Vec<String>) {
        let Some(positional) = self.pipeline_positions.remove(source) else {
            return;
        };
        let mut index = positional.ordinal.clone();
        for op in positional.ops.iter().rev() {
            index = match op {
                PositionOp::Step(step) => format!("({index}) * ({step})"),
                PositionOp::Skip(count) => format!("({index}) + ({count})"),
                PositionOp::Rev(len) => format!("({len}) - 1 - ({index})"),
            };
        }
        self.sealed_positions.insert(
            source.to_string(),
            SealedPosition {
                ordinal: positional.ordinal.clone(),
                len: positional.len,
                construction_len: steps.len() + 1,
            },
        );
        steps.insert(0, format!("let {}: u64 = {index}", positional.token));
    }

    fn active_positional(
        &mut self,
        source: &str,
        steps: &mut Vec<String>,
    ) -> Option<PipelinePosition> {
        let positional = self.pipeline_positions.get(source).cloned();
        self.seal_positions(source, steps);
        positional
    }

    fn position_len(
        &mut self,
        source: String,
        setup: &mut Vec<String>,
        adapter: u32,
        update: impl FnOnce(&str) -> (String, Option<PositionOp>),
    ) -> (String, bool) {
        let Some(mut positional) = self.pipeline_positions.remove(&source) else {
            return (source, false);
        };
        let len = self.unique_local(format!("baPositionLen{}_{adapter}", positional.token));
        let (formula, op) = update(&positional.len.clone());
        setup.push(format!("let {len}: u64 = {formula}"));
        if let Some(op) = op {
            positional.ops.push(op);
        }
        positional.len = len.clone();
        let source = format!("0..{len}");
        self.pipeline_positions.insert(source.clone(), positional);
        (source, true)
    }

    // Prove that an overloaded slice dereference borrows a whole Vec field.
    // Follow reference provenance through the resolved implementation. A
    // computed slice, a branch, a store or an arbitrary call can change the
    // selected elements or have effects, so none can be bypassed.
    pub(super) fn deref_vec_field(&self, owner: Ty<'tcx>, mutable: bool) -> Option<String> {
        use rustc_middle::mir::{self, Operand, PlaceElem, Rvalue, StatementKind, TerminatorKind};

        let tcx = self.tcx;
        let ty::Adt(def, args) = *owner.kind() else {
            return None;
        };
        if !def.is_struct() || tcx.is_diagnostic_item(sym::Vec, def.did()) {
            return None;
        }
        let tr = if mutable {
            tcx.lang_items().deref_mut_trait()?
        } else {
            tcx.lang_items().deref_trait()?
        };
        let method = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|i| i.is_fn())?
            .def_id;
        let (target, _) = self.resolved(method, tcx.mk_args(&[owner.into()]));
        if target == method || !tcx.is_mir_available(target) {
            return None;
        }
        let body = tcx.optimized_mir(target);
        let mut fields = HashMap::new();
        let mut seen = HashSet::new();
        let mut bb = mir::START_BLOCK;
        while seen.insert(bb) {
            let block = &body.basic_blocks[bb];
            for statement in &block.statements {
                match &statement.kind {
                    StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
                        fields.remove(local);
                    }
                    StatementKind::Nop => {}
                    StatementKind::Assign(assign) => {
                        let (dest, value) = &**assign;
                        let dest = dest.as_local()?;
                        if dest.as_usize() == 1 {
                            return None;
                        }
                        let field = match value {
                            Rvalue::Ref(_, _, place) => match place.projection.as_slice() {
                                [PlaceElem::Deref, PlaceElem::Field(index, _)]
                                    if place.local.as_usize() == 1 =>
                                {
                                    let field = &def.non_enum_variant().fields[*index];
                                    let field_ty = field.ty(tcx, args).skip_normalization();
                                    if !tcx
                                        .is_diagnostic_item(sym::Vec, field_ty.ty_adt_def()?.did())
                                    {
                                        return None;
                                    }
                                    *index
                                }
                                [PlaceElem::Deref] => *fields.get(&place.local)?,
                                _ => return None,
                            },
                            Rvalue::Use(Operand::Copy(p) | Operand::Move(p), _) => {
                                *fields.get(&p.as_local()?)?
                            }
                            _ => return None,
                        };
                        fields.insert(dest, field);
                    }
                    _ => return None,
                }
            }
            match &block.terminator().kind {
                TerminatorKind::Return => {
                    let index = *fields.get(&mir::RETURN_PLACE)?;
                    return Some(ident(def.non_enum_variant().fields[index].name));
                }
                TerminatorKind::Goto { target } => bb = *target,
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } if args.len() == 1 && func.const_fn_def()?.0 == method => {
                    let input = args[0].node.place()?.as_local()?;
                    let field = *fields.get(&input)?;
                    fields.insert(destination.as_local()?, field);
                    bb = *next;
                }
                _ => return None,
            }
        }
        None
    }

    // Ordered-map iteration has a deterministic ascending order in both
    // Rust and the sorted-pair representation. Shared iteration cannot move
    // out of the map, so copy Copy leaves bitwise and clone only standard
    // structural containers whose clone is an inert snapshot. A handwritten
    // Clone implementation would make that snapshot observable and stays
    // unsupported.
    fn ordered_snapshot_part(&self, part: Ty<'tcx>, access: String) -> Result<String, String> {
        if self.program.types.is_copy(part) {
            return Ok(access);
        }
        let clone_method = self
            .tcx
            .lang_items()
            .clone_fn()
            .ok_or("Clone::clone")?;
        if !self.program.types.cloneable_data(part)
            || self.handwritten_clone_in_tree(part, clone_method, 0, &mut HashSet::new())
        {
            return Err("ordered map iterator data".into());
        }
        Ok(format!("({access}).clone()"))
    }

    fn ordered_map_iter_source(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        op: &str,
        before_args: bool,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<(String, bool), String> {
        if self.check.expr_ty_adjusted(recv).is_mutable_ptr() {
            return Err("mutable ordered map iteration".into());
        }
        let ty = self.check.expr_ty(recv).peel_refs();
        let Some((key, value)) = self.program.types.tree_map_parts(ty) else {
            return Err("ordered map iterator receiver".into());
        };
        // Iteration walks the stored order without comparing keys.
        let path = key.ty_adt_def()
            .is_some_and(|def| crate::types::is_std_path_buf(self.tcx, def.did()));
        if wide_int(key) || !path && !self.blood_ordered(key) {
            return Err("ordered map iterator key".into());
        }
        let key_ty = self.ty(key)?;
        let value_ty = self.ty(value)?;
        let source = self.collection(recv, before_args, setup)?;
        let n = recv.hir_id.local_id.as_u32();
        let mut current = item.clone();
        if key.has_param() || value.has_param() {
            // Blood keeps generic vector elements as views unless the loop
            // first takes an owned snapshot. Cloning the pair is exact here:
            // shared ordered iteration only exposes immutable data, and the
            // clone must be structural rather than a user implementation.
            let clone_method = self
                .tcx
                .lang_items()
                .clone_fn()
                .ok_or("Clone::clone")?;
            if self.handwritten_clone_in_tree(key, clone_method, 0, &mut HashSet::new())
                || self.handwritten_clone_in_tree(value, clone_method, 0, &mut HashSet::new())
            {
                return Err("ordered map iterator data".into());
            }
            let owner = self.unique_local(format!("baTreeOwner{n}"));
            steps.push(format!(
                "let {owner}: ({key_ty}, {value_ty}) = ({current}).clone()"
            ));
            current = owner;
        }
        if op == "keys" {
            let out = self.unique_local(format!("baTreeKey{n}"));
            let part = self.ordered_snapshot_part(key, format!("{current}.0"))?;
            steps.push(format!("let {out}: {key_ty} = {part}"));
            *item = out;
        } else if op == "values" {
            let out = self.unique_local(format!("baTreeValue{n}"));
            let part = self.ordered_snapshot_part(value, format!("{current}.1"))?;
            steps.push(format!("let {out}: {value_ty} = {part}"));
            *item = out;
        } else {
            let key_out = self.unique_local(format!("baTreeKey{n}"));
            let value_out = self.unique_local(format!("baTreeValue{n}"));
            let pair = self.unique_local(format!("baTreePair{n}"));
            let key_part = self.ordered_snapshot_part(key, format!("{current}.0"))?;
            let value_part = self.ordered_snapshot_part(value, format!("{current}.1"))?;
            steps.push(format!("let {key_out}: {key_ty} = {key_part}"));
            steps.push(format!("let {value_out}: {value_ty} = {value_part}"));
            steps.push(format!("let {pair} = ({key_out}, {value_out})"));
            *item = pair;
        }
        Ok((source, false))
    }

    // With fewer than 2^32 values in each range the entire product
    // fits in u64. Map each ordinal back to its pair without constructing
    // a vector. The loop is empty when either range is empty, so division
    // by the width of an empty row cannot execute.
    fn range_product(
        &mut self,
        call: &'tcx Expr<'tcx>,
        inputs: [&'tcx Expr<'tcx>; 2],
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<(String, bool), String> {
        let Some(pair) = self.program.types.immutable_iterator_item(self.check.expr_ty(call)) else {
            return Err("cartesian product item".into());
        };
        let ty::Tuple(fields) = pair.kind() else {
            return Err("cartesian product item".into());
        };
        if fields.len() != 2 {
            return Err("cartesian product item".into());
        }
        let mut bounds = Vec::new();
        for (input, field) in inputs.into_iter().zip(fields.iter()) {
            let ty = self.check.expr_ty(input);
            let ty::Adt(def, args) = ty.kind() else {
                return Err("cartesian product range".into());
            };
            let inclusive = self.tcx.is_lang_item(def.did(), crate::LangItem::RangeInclusiveStruct);
            if !(inclusive || self.program.types.integer_range(ty)) || args.type_at(0) != field {
                return Err("cartesian product range".into());
            }
            match field.kind() {
                ty::Uint(ty::UintTy::U8 | ty::UintTy::U16)
                | ty::Int(ty::IntTy::I8 | ty::IntTy::I16) => {}
                ty::Uint(ty::UintTy::U32) | ty::Int(ty::IntTy::I32) if inclusive => {
                    return Err("cartesian product inclusive range".into());
                }
                ty::Uint(ty::UintTy::U32) | ty::Int(ty::IntTy::I32) => {}
                _ => return Err("cartesian product range".into()),
            }
            let serial = input.hir_id.local_id.as_u32();
            let (start, end, guard) = match self.range_bounds(input, setup)? {
                Some((start, end, _)) => (start, end, String::new()),
                None if inclusive && !self.check.expr_ty_adjusted(input).is_ref() => {
                    let range = self.unique_local(format!("baInclusiveRange{serial}"));
                    setup.push(format!("let {range}: {} = {}", self.ty(ty)?, self.expr(input)?));
                    (format!("{range}.start"), format!("{range}.end"), format!("!{range}.exhausted && "))
                }
                None => return Err("cartesian product range".into()),
            };
            let length = self.unique_local(format!("baRangeSize{serial}"));
            let (cmp, extra) = if inclusive { ("<=", " + 1") } else { ("<", "") };
            // Widen both bounds before subtraction, including signed intervals
            // which cross zero. The offset within either dimension fits i64.
            setup.push(format!(
                "let {length}: u64 = if {guard}{start} {cmp} {end} {{ ({end}.to_i64() - {start}.to_i64(){extra}).to_u64() }} else {{ 0 }}"
            ));
            bounds.push((start, length, self.ty(field)?));
        }
        let (left, rows, a) = &bounds[0];
        let (right, width, b) = &bounds[1];
        let serial = call.hir_id.local_id.as_u32();
        let total = self.unique_local(format!("baProductSize{serial}"));
        let pair = self.unique_local(format!("baProductItem{serial}"));
        setup.push(format!("let {total}: u64 = {rows} * {width}"));
        steps.push(format!(
            "let {pair} = (({left}.to_i64() + ({item} / {width}).to_i64()).to_{a}(), ({right}.to_i64() + ({item} % {width}).to_i64()).to_{b}())"
        ));
        *item = pair;
        Ok((format!("0..{total}"), false))
    }

    // Collects a proven pipeline of owned text into a vector.
    pub(crate) fn text_items(&mut self, source: &'tcx Expr<'tcx>, target: &str) -> Result<Vec<String>, String> {
        let (mut setup, mut steps) = (Vec::new(), Vec::new());
        let binder = self.unique_local("baTextItem".into());
        let mut item = binder.clone();
        let (range, _) = self.pipeline(source, false, &mut setup, &mut steps, &mut item)?;
        steps.push(format!("{target}.push({item})"));
        setup.push(format!("let {target}: Vec<str> = []"));
        setup.push(format!("for {binder} in {range} {}", block(&steps)));
        Ok(setup)
    }

    pub(super) fn pipeline(
        &mut self,
        x: &'tcx Expr<'tcx>,
        before_args: bool,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<(String, bool), String> {
        self.pipeline_mode(x, before_args, setup, steps, item, false)
    }

    fn pipeline_mode(
        &mut self,
        x: &'tcx Expr<'tcx>,
        before_args: bool,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
        prefer_indexed: bool,
    ) -> Result<(String, bool), String> {
        if self.enumerated_chunk_candidate(x) {
            // Row-major chunk cursors are finite positional sources. Prove the
            // factory and transition once at the innermost end of an adapter
            // chain, then let ordinary filter/map/terminal logic compose the
            // per-item steps in pull order.
            let mut chunk_setup = Vec::new();
            let mut chunk_steps = Vec::new();
            let mut chunk_item = item.clone();
            if let Ok(range) = self.mapped_chunks(x, &mut chunk_setup, &mut chunk_steps, &mut chunk_item) {
                setup.extend(chunk_setup);
                steps.extend(chunk_steps);
                *item = chunk_item;
                return Ok((range, false));
            }
        }
        if let E::Path(ref path) = x.kind
            && let Res::Local(key) = self.check.qpath_res(path, x.hir_id)
            && self.lazy_iterators.contains_key(&key)
        {
            let init = self.lazy_iterators.remove(&key).expect("lazy iterator");
            return self.pipeline_mode(init, before_args, setup, steps, item, prefer_indexed);
        }
        if let E::Call(fun, [input]) = x.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter)
        {
            // UFCS into_iter is the same receiver conversion as method syntax.
            // Re-entering the pipeline restricts it to the standard sources
            // whose conversion semantics are already proven there; custom
            // IntoIterator implementations remain unsupported sources.
            return self.pipeline_mode(input, before_args, setup, steps, item, prefer_indexed);
        }
        let source_ty = self.check.expr_ty(x);
        if self.program.types.vec_peekable_item(source_ty).is_some()
            || (!prefer_indexed
                && self.expr_local(x).is_some()
                && self.program.types.vec_into_iter(source_ty))
        {
            // Prior pulls have already removed their items from the vector.
            // Fresh into_iter() expressions still need the owned collection
            // checks below. Indexed consumers use the positional path.
            return Ok((self.expr(x)?, false));
        }
        if let ty::Adt(def, params) = self.check.expr_ty(x).kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && let element = params.type_at(0)
            && (element.is_numeric() || element.is_bool() || element.is_char())
        {
            // An owned Option supplies at most one item. Evaluate even an
            // empty source (e.g. option.take()) exactly once before the loop.
            let n = x.hir_id.local_id.as_u32();
            let option = self.unique_local(format!("baOption{n}"));
            let value = self.unique_local(format!("baValue{n}"));
            let payload = self.unique_local(format!("baPayload{n}"));
            setup.push(format!(
                "let {option}: Option<{}> = {}",
                self.ty(element)?,
                self.expr(x)?
            ));
            steps.push(format!(
                "let {value} = match {option} {{ .Some({payload}) => {payload}, .None => break }}"
            ));
            *item = value;
            return Ok(("0..1u64".into(), false));
        }
        if let E::Call(fun, [value, count]) = x.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && !id.is_local()
            && self.tcx.crate_name(id.krate).as_str() == "core"
            && matches!(
                self.tcx.def_path_str(id).as_str(),
                "core::iter::repeat_n" | "std::iter::repeat_n"
            )
            && let ty = self.check.expr_ty(value)
            && self.repeatable_clone_element(ty)
        {
            let n = x.hir_id.local_id.as_u32();
            let element = self.unique_local(format!("baRepeatValue{n}"));
            let len = self.unique_local(format!("baRepeatLen{n}"));
            setup.push(format!(
                "let {element}: {} = {}",
                self.ty(ty)?,
                self.expr(value)?
            ));
            setup.push(format!("let {len}: u64 = {}", self.expr(count)?));
            *item = if ty.is_primitive() && !wide_int(ty) {
                element
            } else {
                format!("({element}).clone()")
            };
            return Ok((format!("0..{len}"), false));
        }
        if let E::MethodCall(_, recv, args, _) = x.kind {
            let id = self
                .check
                .type_dependent_def_id(x.hir_id)
                .ok_or("iterator method")?;
            let op = self.tcx.item_name(id);
            let ty = self.check.expr_ty(recv).peel_refs();
            if op.as_str() == "iter" && args.is_empty() && self.ndarray_inherent(id, ty) == Some(1)
                && self.local_field_place(recv)
            {
                return Ok((format!("{}.data", self.expr(recv)?), true));
            }
            if op.as_str() == "tuple_windows" && args.is_empty() && self.itertools_default(x, id) {
                let Some(pair) = self.program.types.immutable_iterator_item(self.check.expr_ty(x)) else {
                    return Err("tuple windows item".into());
                };
                let ty::Tuple(parts) = pair.kind() else {
                    return Err("tuple windows item".into());
                };
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                let element = match parts.as_slice() {
                    [a, b] if a == b => match a.kind() {
                        ty::Ref(_, inner, hir::Mutability::Not)
                            if !inner.is_ref() && !inner.has_non_region_param()
                                && self.tcx.type_is_copy_modulo_regions(env, *inner) => *inner,
                        _ => return Err("tuple windows item".into()),
                    },
                    _ => return Err("tuple windows item".into()),
                };
                let E::MethodCall(_, collection, [], _) = recv.kind else {
                    return Err("tuple windows receiver".into());
                };
                // Only built-in dereferences and Vec's standard slice view
                // preserve the receiver when we emit an indexed read.
                let source_element = match self.check.expr_ty(collection).peel_refs().kind() {
                    ty::Slice(t) | ty::Array(t, _) => *t,
                    ty::Adt(def, args)
                        if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                            && self.program.types.global_allocator(args) => args.type_at(0),
                    _ => return Err("tuple windows receiver".into()),
                };
                if source_element != element
                    || !self.check.type_dependent_def_id(recv.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
                {
                    return Err("tuple windows receiver".into());
                }
                let n = x.hir_id.local_id.as_u32();
                let source = self.unique_local(format!("baWindowSource{n}"));
                let len = self.unique_local(format!("baWindowLen{n}"));
                let pair = self.unique_local(format!("baWindowPair{n}"));
                setup.push(format!("let {source}: [{}] = {}[..]", self.ty(element)?, self.expr(collection)?));
                setup.push(format!("let {len}: u64 = if {source}.len() < 2 {{ 0 }} else {{ {source}.len() - 1 }}"));
                steps.push(format!("let {pair} = ({source}[{item}], {source}[{item} + 1])"));
                *item = pair;
                return Ok((format!("0..{len}"), false));
            }
            if op.as_str() == "cartesian_product"
                && let [other] = args
                && self.itertools_default(x, id)
            {
                return self.range_product(x, [recv, other], setup, steps, item);
            }
            // Vec::into_iter().rev() pulls each owned element from the back.
            // Unlike the immutable-source reversal below, do not materialize
            // it with clones: pop moves every element exactly once, preserving
            // ownership and drop order for affine and generic elements.
            if self.iterator_method(x, "rev") && args.is_empty() {
                let input = match recv.kind {
                    E::MethodCall(_, input, [], _) => self
                        .check
                        .type_dependent_def_id(recv.hir_id)
                        .filter(|into| self.standard_collection_iter_method(*into, "into_iter"))
                        .map(|_| input),
                    E::Call(fun, [input])
                        if matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(into, _)
                            if self.standard_collection_iter_method(into, "into_iter")) =>
                    {
                        Some(input)
                    }
                    _ => None,
                };
                if let Some(input) = input
                    && !self.check.expr_ty_adjusted(input).is_ref()
                    && let ty::Adt(def, vec_args) = self.check.expr_ty(input).kind()
                    && self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && self.program.types.global_allocator(vec_args)
                {
                    let n = x.hir_id.local_id.as_u32();
                    // Evaluate the receiver once before the first pop.
                    let storage = self.collection(input, true, setup)?;
                    let len = self.unique_local(format!("baOwnedRevLen{n}"));
                    let value = self.unique_local(format!("baOwnedRevValue{n}"));
                    setup.push(format!("let {len}: u64 = {storage}.len()"));
                    steps.push(format!(
                        "let {value} = match (try {storage}.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}"
                    ));
                    *item = value;
                    self.owned_move_items.insert(x.hir_id);
                    return Ok((format!("0..{len}"), false));
                }
            }
            // `repeat(value).take(count)` is finite even though Repeat itself
            // is infinite. Evaluate value and count once, in method-call order,
            // then iterate that many copies of the immutable scalar value.
            if op.as_str() == "take"
                && self
                    .tcx
                    .trait_of_assoc(id)
                    .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
                && let [count] = args
                && let Some(value) = self.repeat_value(recv)
            {
                let element_ty = self.check.expr_ty(value);
                let scalar = element_ty.is_primitive() && !wide_int(element_ty);
                if !self.repeatable_clone_element(element_ty) {
                    return Err("repeat element".into());
                }
                let n = x.hir_id.local_id.as_u32();
                let element = self.unique_local(format!("baRepeatValue{n}"));
                let len = self.unique_local(format!("baRepeatLen{n}"));
                setup.push(format!(
                    "let {element}: {} = {}",
                    self.ty(element_ty)?,
                    self.expr(value)?
                ));
                setup.push(format!("let {len}: u64 = {}", self.expr(count)?));
                *item = if scalar {
                    element
                } else {
                    format!("({element}).clone()")
                };
                return Ok((format!("0..{len}"), false));
            }
            if args.is_empty()
                && self.inherent_slice_method(id, &["iter", "iter_mut"])
                && let E::Path(ref path) = recv.kind
                && self.fixed_local(recv)
                && let mutable = op.as_str() == "iter_mut"
                && let Some(field) = self.deref_vec_field(ty, mutable)
            {
                let base = self.path(recv, path)?;
                let mode = if mutable { "mut " } else { "" };
                return Ok((format!("{mode}{base}.{field}"), !mutable));
            }
            let tree_cursor = (matches!(op.as_str(), "iter" | "keys" | "values")
                && self.tcx.trait_of_assoc(id).is_none())
                || (op.as_str() == "into_iter"
                    && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                        self.tcx.is_diagnostic_item(sym::IntoIterator, tr)
                    }));
            if args.is_empty()
                && tree_cursor
                && !id.is_local()
                && matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc" | "core")
                && self.program.types.tree_map(ty)
            {
                let op = if op.as_str() == "into_iter" { "iter" } else { op.as_str() };
                return self.ordered_map_iter_source(recv, op, before_args, setup, steps, item);
            }
            if self.visit_reads.contains(&recv.hir_id) && op.as_str() == "iter" {
                return Ok((self.expr(recv)?, true));
            }
            // Rust leaves hash iteration order unspecified. Use a checked
            // visit sequence for order-sensitive consumers. Only proven
            // order-independent operations may use Blood's own key order.
            let into_iter_owned = op.as_str() == "into_iter"
                && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                    self.tcx.def_path_str(tr).ends_with("IntoIterator")
                })
                && !matches!(self.check.expr_ty(recv).kind(), ty::Ref(..));
            if args.is_empty()
                && (matches!(op.as_str(), "keys" | "values" | "iter")
                    && self.tcx.trait_of_assoc(id).is_none()
                    || into_iter_owned)
                && !id.is_local()
                && matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc" | "core")
                && (self.program.types.hash_map(ty) || self.program.types.hash_set(ty))
            {
                if self.hash_reduce == 0 {
                    if op.as_str() == "keys"
                        && self.shared_map_projection(recv).is_some()
                        && let ty::Adt(_, args) = ty.kind()
                        && let Some(order) = self.hash_order(recv, args.type_at(0), "BaMapOrder", "keys_view")?
                    {
                        return Ok((order, true));
                    }
                    if (op.as_str() == "iter" || into_iter_owned) && self.program.types.hash_map(ty)
                        && let Some(order) = self.ordered_map_pairs(x, recv, into_iter_owned, steps, item)?
                    {
                        return Ok((order, false));
                    }
                    if op.as_str() == "iter" && self.program.types.hash_map(ty) {
                        return self.local_hash_visit(recv, setup, steps, item);
                    }
                    if op.as_str() == "iter" && self.local_generic_set(recv)
                        && self.inherent_std_call(x, "iter")
                    {
                        return self.generic_set_visit(recv, setup, item);
                    }
                    if op.as_str() == "iter" && self.copies_set_item(x)
                        && let Some(order) = self.set_order(recv)?
                    {
                        return Ok((order, true));
                    }
                    return Err("hash iteration order".into());
                }
                // Order-independence also constrains what the terminal may
                // observe: sums and products are only exact on unsigned
                // integers (signed overflow and float rounding both depend
                // on order), and min/max only on totally ordered scalars of
                // one component, never on pairs.
                if self.hash_reduce != 1 && op.as_str() == "iter" && matches!(self.hash_reduce, 2 | 3) {
                    return Err("hash reduce item".into());
                }
                fn scalar_zero<'a>(text: Option<String>, boolean: bool, numeric: bool) -> Option<String> {
                    if boolean {
                        Some("false".into())
                    } else if numeric {
                        text.map(|text| format!("0{text}"))
                    } else {
                        None
                    }
                }
                let is_map = self.program.types.hash_map(ty);
                let ty::Adt(_, cargs) = ty.kind() else {
                    return Err("hash iterator shape".into());
                };
                let key_ty = cargs.type_at(0);
                if matches!(op.as_str(), "keys" | "values") && !is_map {
                    return Err("hash set keys".into());
                }
                // A scalar extremum observes only values. Reading the dense
                // value slice avoids copying (or even hashing) a generic key.
                if is_map && op.as_str() == "values" && self.hash_reduce == 3
                    && matches!(cargs.type_at(1).kind(), ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool)
                    && self.expr_local(recv).is_some()
                {
                    return Ok((format!("{}.values_view()", self.expr(recv)?), false));
                }
                // Consuming a map yields owned pairs. The order-free chain
                // check rules out positional adaptors and impure callbacks.
                if is_map && into_iter_owned && self.hash_reduce == 5
                    && self.expr_local(recv).is_some()
                    && matches!(cargs.type_at(1).kind(), ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool)
                {
                    let pairs = self.unique_local(format!("baEntries{}", x.hir_id.local_id.as_u32()));
                    let map = self.direct_value(recv)?;
                    setup.push(format!("let {pairs} = ({map}).into_entries()"));
                    self.owned_move_items.insert(x.hir_id);
                    return Ok((format!("move {pairs}"), false));
                }
                let key_copy = self.program.types.is_copy(key_ty);
                if !key_copy && !self.program.types.cloneable_data(key_ty) {
                    return Err("hash iterator key".into());
                }
                let n = x.hir_id.local_id.as_u32();
                // The map expression is shared-read in the view and in every
                // lookup, so a plain local receiver can be named inline. An
                // effectful or temporary receiver would be evaluated twice.
                let mut inner = recv;
                while let E::AddrOf(_, hir::Mutability::Not, next) = inner.kind {
                    inner = next;
                }
                let mut place = inner;
                loop {
                    match place.kind {
                        E::Path(_) => break,
                        E::Field(next, _) => place = next,
                        _ => return Err("hash iterator receiver".into()),
                    }
                }
                let base = self.expr(recv)?;
                let view = if is_map { "keys_view" } else { "items_view" };
                let source = format!("{base}.{view}()");
                let component_early = if op.as_str() == "keys" || !is_map {
                    key_ty
                } else {
                    cargs.type_at(1)
                };
                if self.hash_reduce == 2 && !matches!(component_early.kind(), ty::Uint(_)) {
                    return Err("hash reduce item".into());
                }
                if self.hash_reduce == 3
                    && !matches!(
                        component_early.kind(),
                        ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool
                    )
                {
                    return Err("hash reduce item".into());
                }
                match op.as_str() {
                    "keys" if key_copy => return Ok((source, false)),
                    "iter" | "into_iter" if !is_map && key_copy => return Ok((source, false)),
                    _ => {}
                }
                let component_ty = if op.as_str() == "keys" || !is_map {
                    key_ty
                } else {
                    cargs.type_at(1)
                };
                if self.hash_reduce == 2 && !matches!(component_ty.kind(), ty::Uint(_)) {
                    return Err("hash reduce item".into());
                }
                if self.hash_reduce == 3
                    && !matches!(
                        component_ty.kind(),
                        ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool
                    )
                {
                    return Err("hash reduce item".into());
                }
                let value_ty = if is_map { cargs.type_at(1) } else { key_ty };
                // The value copied out of the lookup is observable exactly as
                // the shared reference Rust yields: any cloneable value type
                // is exact, because reading a copy cannot be told apart from
                // reading the original inside a frozen map.
                if !self.program.types.is_copy(value_ty)
                    && !self.program.types.cloneable_data(value_ty)
                {
                    return Err("hash iterator value".into());
                }
                let key = self.unique_local(format!("baHashKey{n}"));
                if key_copy {
                    steps.push(format!("let {key} = {item}"));
                } else {
                    // A cloned key is indistinguishable from the shared key
                    // Rust yields: the map is frozen for the whole iteration.
                    steps.push(format!("let {key} = ({item}).clone()"));
                }
                if !is_map || op.as_str() == "keys" {
                    *item = key;
                    return Ok((source, false));
                }
                let zero_value = if let Some(z) = scalar_zero(self.ty(value_ty).ok(), value_ty.is_bool(), value_ty.is_numeric()) {
                    z
                } else if matches!(value_ty.kind(), ty::Char) {
                    "0u32".to_owned()
                } else if matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String)) {
                    "\"\"".to_owned()
                } else if matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_diagnostic_item(sym::Vec, def.did())) {
                    "[]".to_owned()
                } else if matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)) {
                    format!("{}.None", self.ty(value_ty)?)
                } else {
                    return Err("hash iterator value".into())
                };
                let value = self.unique_local(format!("baHashValue{n}"));
                steps.push(format!(
                    "let {value}: {} = ({base}.lookup({key})).unwrap_or({zero_value})",
                    self.ty(value_ty)?
                ));
                if op.as_str() == "values" {
                    *item = value;
                } else {
                    let pair = self.unique_local(format!("baHashPair{n}"));
                    steps.push(format!("let {pair} = ({key}, {value})"));
                    *item = pair;
                }
                return Ok((source, false));
            }
            if matches!(op.as_str(), "iter" | "into_iter")
                && args.is_empty()
                && let Some((base, width)) = self.symbolic_array_chunks(recv, "as_chunks")
            {
                let n = x.hir_id.local_id.as_u32();
                let captured = self.expr_substitutions.get(&base.hir_id).cloned();
                let base = match captured {
                    Some(captured) => captured,
                    None => self.collection(base, true, setup)?,
                };
                let size = self.unique_local(format!("baGroupWidth{n}"));
                setup.push(format!("let {size}: u64 = {}", self.const_param(width)?));
                let count = self.unique_local(format!("baGroupLen{n}"));
                setup.push(format!("let {count}: u64 = {base}.len() / {size}"));
                let token = self.unique_local(format!("baGroupIndex{n}"));
                let chunk = self.unique_local(format!("baGroup{n}"));
                let start = format!("{token} * {size}");
                steps.push(format!("let {chunk} = {base}[{start}..{start} + {size}]"));
                let ordinal = item.clone();
                *item = chunk;
                let source = format!("0..{count}");
                self.pipeline_positions.insert(
                    source.clone(),
                    PipelinePosition { len: count, ops: Vec::new(), token, ordinal },
                );
                return Ok((source, false));
            }
            if (self.overlapping_slice_groups(id) || matches!(op.as_str(), "chunks" | "chunks_exact"))
                && let [width] = args
                && !id.is_local()
                && self.tcx.crate_name(id.krate).as_str() == "core"
                && self.tcx.trait_of_assoc(id).is_none()
                && (ty.is_array()
                    || ty.is_slice()
                    || ty
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            {
                let element = match ty.kind() {
                    ty::Array(element, _) | ty::Slice(element) => *element,
                    ty::Adt(_, params) => params.type_at(0),
                    _ => return Err("grouped slice element".into()),
                };
                self.ty(element)?;
                let n = x.hir_id.local_id.as_u32();
                let base = self.collection(recv, true, setup)?;
                let size = self.unique_local(format!("baGroupWidth{n}"));
                setup.push(format!("let {size}: u64 = {}", self.expr(width)?));
                // All three constructors reject a zero width when the adapter
                // is created, including on an empty slice.
                setup.push(format!("assert {size} > 0"));
                let count = self.unique_local(format!("baGroupLen{n}"));
                let len = format!("{base}.len()");
                let formula = match op.as_str() {
                    "chunks_exact" => format!("{len} / {size}"),
                    "chunks" => {
                        format!("if {len} == 0 {{ 0 }} else {{ (({len} - 1) / {size}) + 1 }}")
                    }
                    _ => Self::window_count(&len, &size),
                };
                setup.push(format!("let {count}: u64 = {formula}"));
                let token = self.unique_local(format!("baGroupIndex{n}"));
                let chunk = self.unique_local(format!("baGroup{n}"));
                let start = if self.overlapping_slice_groups(id) {
                    token.clone()
                } else {
                    format!("{token} * {size}")
                };
                let construction = if op.as_str() == "chunks" {
                    let end = self.unique_local(format!("baGroupEnd{n}"));
                    vec![
                        format!(
                            "let {end}: u64 = if {size} > ({base}.len() - {start}) {{ {base}.len() }} else {{ {start} + {size} }}"
                        ),
                        format!("let {chunk} = {base}[{start}..{end}]"),
                    ]
                } else {
                    vec![format!("let {chunk} = {base}[{start}..{start} + {size}]")]
                };
                steps.extend(construction);
                if op.as_str() == "chunks_exact" {
                    self.chunk_starts.insert(x.hir_id, start);
                }
                let ordinal = item.clone();
                *item = chunk;
                let source = format!("0..{count}");
                self.pipeline_positions.insert(
                    source.clone(),
                    PipelinePosition {
                        len: count,
                        ops: Vec::new(),
                        token,
                        ordinal,
                    },
                );
                return Ok((source, false));
            }
            let bytes = op.as_str() == "bytes";
            if (bytes || matches!(op.as_str(), "chars" | "char_indices"))
                && args.is_empty()
                && !id.is_local()
                && self.tcx.crate_name(id.krate).as_str() == "core"
                && self.tcx.trait_of_assoc(id).is_none()
                && (ty.is_str()
                    || ty
                        .ty_adt_def()
                        .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String)))
            {
                // Snapshot the text before fold seeds or move captures run.
                let n = x.hir_id.local_id.as_u32();
                let text = self.unique_local(format!("baText{n}"));
                let scalar = self.unique_local(format!("baChar{n}"));
                if bytes {
                    // The view borrows the copy, not a place a closure edits.
                    let copy = self.unique_local(format!("baOwned{n}"));
                    // A split item is a view: clone() preserves the view,
                    // while to_owned() copies its text into the snapshot.
                    setup.push(format!("let {copy}: str = ({}).clone()", self.owned_text_expr(recv)?));
                    setup.push(format!("let {text}: [u8] = {copy}"));
                    return Ok((text, true));
                }
                setup.push(format!("let {text}: str = {}", self.owned_text_expr(recv)?));
                steps.push(format!("let {scalar}: u32 = {item}"));
                if op.as_str() == "char_indices" {
                    self.program
                        .types
                        .helpers
                        .borrow_mut()
                        .insert("baCharWidth".to_owned());
                    let offset = self.unique_local(format!("baOffset{n}"));
                    let pair = self.unique_local(format!("baIndexedChar{n}"));
                    setup.push(format!("let {offset}: u64 = 0"));
                    steps.push(format!("let {pair} = ({offset}, {scalar})"));
                    steps.push(format!("{offset} += baCharWidth({scalar})"));
                    *item = pair;
                } else {
                    *item = scalar;
                }
                return Ok((format!("std.text.chars({text})"), false));
            }
            if let Some(parts) = self.text_parts(id, recv, args, setup)? {
                let part = self.unique_local(format!("baPart{}", x.hir_id.local_id.as_u32()));
                steps.push(format!("let {part} = {item}"));
                // Only baSplit returns views. The whitespace helpers own
                // their strings and match_indices yields a tuple.
                if op.as_str() == "split" {
                    self.text_views.insert(part.clone());
                }
                *item = part;
                return Ok((format!("move {parts}"), false));
            }
            if matches!(op.as_str(), "iter" | "into_iter")
                && args.is_empty()
                && let Some((base, width, element, chunk)) = self.direct_array_chunks_parts(recv)
            {
                let n = x.hir_id.local_id.as_u32();
                let source_name = self.unique_local(format!("baDirectChunks{n}"));
                let len = self.unique_local(format!("baDirectChunksLen{n}"));
                setup.push(format!(
                    "let {source_name}: [{}] = {}",
                    self.ty(element)?,
                    self.expr(base)?
                ));
                setup.push(format!("let {len}: u64 = {source_name}.len() / {width}"));
                let token = self.unique_local(format!("baChunkIndex{n}"));
                let value = self.unique_local(format!("baChunkValue{n}"));
                let view = ArrayChunks {
                    source: source_name,
                    len: len.clone(),
                    width,
                    array_ty: self.ty(chunk)?,
                };
                let ordinal = item.clone();
                steps.push(format!(
                    "let {value}: {} = {}",
                    view.array_ty,
                    self.array_chunk_value(&view, &token)
                ));
                *item = value;
                let indexed = format!("0..{len}");
                self.pipeline_positions.insert(
                    indexed.clone(),
                    PipelinePosition {
                        len,
                        ops: Vec::new(),
                        token,
                        ordinal,
                    },
                );
                return Ok((indexed, false));
            }
            if matches!(op.as_str(), "iter" | "into_iter")
                && args.is_empty()
                && let Some((_, view)) = self.array_chunks_local(recv)
            {
                let n = x.hir_id.local_id.as_u32();
                let token = self.unique_local(format!("baChunkIndex{n}"));
                let value = self.unique_local(format!("baChunkValue{n}"));
                let ordinal = item.clone();
                steps.push(format!(
                    "let {value}: {} = {}",
                    view.array_ty,
                    self.array_chunk_value(&view, &token)
                ));
                *item = value;
                let indexed = format!("0..{}", view.len);
                self.pipeline_positions.insert(
                    indexed.clone(),
                    PipelinePosition {
                        len: view.len,
                        ops: Vec::new(),
                        token,
                        ordinal,
                    },
                );
                return Ok((indexed, false));
            }
            // VecDeque and LinkedList use the same owned sequence
            // representation as Vec, so consuming iteration can move their
            // non-Copy elements through the same pipeline.
            if self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter)
                && self.check.expr_ty_adjusted(recv) == self.check.expr_ty(recv)
                && let ty::Adt(def, params) = self.check.expr_ty(recv).kind()
                && (self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    || self
                        .tcx
                        .is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                    || self
                        .tcx
                        .is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did()))
                && !self.program.types.is_copy(params.type_at(0))
            {
                return self.pipeline_mode(recv, before_args, setup, steps, item, prefer_indexed);
            }
            if op.as_str() == "difference"
                && let [other] = args
                && !id.is_local()
                && self.tcx.trait_of_assoc(id).is_none()
                && self
                    .tcx
                    .impl_of_assoc(id)
                    .and_then(|imp| self.tcx.type_of(imp).skip_binder().ty_adt_def())
                    .is_some_and(|def| {
                        self.tcx
                            .is_diagnostic_item(rustc_span::Symbol::intern("HashSet"), def.did())
                    })
                && self.program.types.hash_set(ty)
            {
                if self.hash_reduce != 5 {
                    return Err("hash iteration order".into());
                }
                let ty::Adt(_, set_args) = ty.kind() else {
                    return Err("hash iterator shape".into());
                };
                let key_ty = set_args.type_at(0);
                if !self.program.types.hash_key(key_ty) || !self.program.types.is_copy(key_ty) {
                    return Err("hash iterator key".into());
                }
                let other_ty = self.check.expr_ty(other).peel_refs();
                if !self.program.types.hash_set(other_ty)
                    || matches!(other_ty.kind(), ty::Adt(_, other_args) if other_args.type_at(0) != key_ty)
                {
                    return Err("hash difference operand".into());
                }
                // The terminal is an unordered set collect, so the arbitrary
                // order inherited from the first set is unobservable. Both
                // operands are evaluated once in Rust receiver-then-argument
                // order, then membership in the second set is exact.
                let base = self.collection(recv, true, setup)?;
                let excluded = self.unique_local(format!("baDifference{}", x.hir_id.local_id.as_u32()));
                setup.push(format!(
                    "let {excluded}: {} = {}",
                    self.ty(other_ty)?,
                    self.expr(other)?
                ));
                steps.push(format!("if {excluded}.contains({item}) {{ continue }}"));
                return Ok((format!("{base}.items_view()"), false));
            }
            if !id.is_local()
                && matches!(op.as_str(), "iter" | "iter_mut" | "into_iter")
                && self.standard_collection_iter_method(id, op.as_str())
                && (ty.is_array()
                    || ty.is_slice()
                    || matches!(ty.kind(), ty::Adt(def, args) if def.is_box() && matches!(args.type_at(0).kind(), ty::Slice(_)))
                    || ty
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
                    || matches!(ty.kind(), ty::Adt(def, params)
                        if (self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                            || self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did()))
                            && self.plain_copy_data(params.type_at(0))))
            {
                let mode = if matches!(
                    self.check.expr_ty_adjusted(recv).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    "mut "
                } else {
                    ""
                };
                if !mode.is_empty() && self.contains_partial_slice(recv) {
                    let view = self.mutable_subslice_view(recv, setup)?
                        .ok_or("mutable iteration over partial slice")?;
                    return Ok((format!("mut {view}"), false));
                }
                let source = self.collection(recv, before_args, setup)?;
                if mode.is_empty() && prefer_indexed {
                    let element = match ty.kind() {
                        ty::Array(element, _) | ty::Slice(element) => *element,
                        ty::Adt(_, params) => params.type_at(0),
                        _ => return Err("iterator element".into()),
                    };
                    if element.is_numeric() || element.is_bool() || element.is_char() {
                        let n = x.hir_id.local_id.as_u32();
                        let len = self.unique_local(format!("baIterLen{n}"));
                        let token = self.unique_local(format!("baIterIndex{n}"));
                        setup.push(format!("let {len}: u64 = {source}.len()"));
                        let ordinal = item.clone();
                        let value = self.unique_local(format!("baIterValue{n}"));
                        steps.push(format!("let {value} = {source}[{token}]"));
                        *item = value;
                        let indexed = format!("0..{len}");
                        self.pipeline_positions.insert(
                            indexed.clone(),
                            PipelinePosition {
                                len,
                                ops: Vec::new(),
                                token,
                                ordinal,
                            },
                        );
                        return Ok((indexed, false));
                    }
                }
                if op.as_str() == "into_iter"
                    && !self.check.expr_ty_adjusted(recv).is_ref()
                    && self.owned_array_input(recv).is_some()
                {
                    return Ok((format!("move {source}"), false));
                }
                return Ok((format!("{mode}{source}"), mode.is_empty()));
            }
            if self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            {
                if op.as_str() == "chain"
                    && let [other] = args
                {
                    let source = self.direct_chain(recv, other, setup)?;
                    return Ok((source, false));
                }
                if op.as_str() == "zip"
                    && let [other] = args
                    && let Some(left_text) = self.direct_chars_receiver(recv)
                    && let Some(right_text) = self.direct_chars_receiver(other)
                {
                    // Materialize both finite immutable texts as scalar
                    // characters. Reading them has no effects, and zip
                    // evaluates its receiver before its argument.
                    let n = x.hir_id.local_id.as_u32();
                    let left_text_name = self.unique_local(format!("baZipLeftText{n}"));
                    let right_text_name = self.unique_local(format!("baZipRightText{n}"));
                    let left_values = self.unique_local(format!("baZipLeftValues{n}"));
                    let right_values = self.unique_local(format!("baZipRightValues{n}"));
                    let raw = self.unique_local(format!("baZipChar{n}"));
                    let scalar = self.unique_local(format!("baZipScalar{n}"));
                    setup.push(format!(
                        "let {left_text_name}: str = ({}).clone()",
                        self.expr(left_text)?
                    ));
                    setup.push(format!("let {left_values}: Vec<u32> = []"));
                    setup.push(format!(
                        "for {raw} in std.text.chars({left_text_name}) {{\n    let {scalar}: u32 = {raw}\n    {left_values}.push({scalar})\n}}"
                    ));
                    setup.push(format!(
                        "let {right_text_name}: str = ({}).clone()",
                        self.expr(right_text)?
                    ));
                    setup.push(format!("let {right_values}: Vec<u32> = []"));
                    setup.push(format!(
                        "for {raw} in std.text.chars({right_text_name}) {{\n    let {scalar}: u32 = {raw}\n    {right_values}.push({scalar})\n}}"
                    ));
                    let len = self.unique_local(format!("baZipLen{n}"));
                    let left_item = self.unique_local(format!("baZipLeft{n}"));
                    let right_item = self.unique_local(format!("baZipRight{n}"));
                    let pair = self.unique_local(format!("baZipPair{n}"));
                    setup.push(format!(
                        "let {len} = if {left_values}.len() < {right_values}.len() {{ {left_values}.len() }} else {{ {right_values}.len() }}"
                    ));
                    steps.push(format!("let {left_item} = {left_values}[{item}]"));
                    steps.push(format!("let {right_item} = {right_values}[{item}]"));
                    steps.push(format!("let {pair} = ({left_item}, {right_item})"));
                    *item = pair;
                    return Ok((format!("0..{len}"), false));
                }
                let before_args = before_args
                    || matches!(
                        op.as_str(),
                        "zip" | "skip" | "take" | "step_by" | "scan" | "rev"
                    )
                    || self.captures_by_value(args);
                let mut reverse_input = recv;
                if op.as_str() == "rev"
                    && let E::Path(ref path) = recv.kind
                    && let Res::Local(key) = self.check.qpath_res(path, recv.hir_id)
                    && let Some(init) = self.lazy_iterators.get(&key)
                {
                    reverse_input = init;
                }
                let child_prefer_indexed = (prefer_indexed
                    || matches!(op.as_str(), "step_by" | "take" | "skip" | "rev" | "zip"))
                    && op.as_str() != "flat_map";
                // An inner zip builds one pair per loop ordinal. Save the ordinal
                // before lowering replaces it with the pair binding.
                let nested_zip = (op.as_str() == "zip" && self.iterator_method(recv, "zip"))
                    .then(|| item.clone());
                // A by-value field operation can consume a cursor even when
                // the row is not snapshot-cloneable. Move each record from
                // the Vec and check the field projection before authorizing
                // that move in trait dispatch.
                let (mut source, indexable) = if op.as_str() == "map"
                    && let [callback] = args
                    && let E::Closure(closure) = callback.kind
                    && let body = self.tcx.hir_body(closure.body)
                    && let [param] = body.params
                    && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind
                    && let E::MethodCall(_, field, [], _) = body.value.kind
                    && self.iterator_method(body.value, "last")
                    && self.owned_iterator_field(field)
                    && let E::Field(base, _) = field.kind
                    && self.expr_local(base) == Some(key)
                    && let Some((rows, record)) = self.owned_vec_into_iter(recv)
                    && !self.program.types.borrowed(record)
                    && record.ty_adt_def().is_some_and(|def| def.did().is_local() && !def.has_dtor(self.tcx))
                {
                    self.owned_move_items.insert(key);
                    (format!("move {}", self.collection(rows, true, setup)?), false)
                } else {
                    self.pipeline_mode(recv, before_args, setup, steps, item, child_prefer_indexed)?
                };
                match (op.as_str(), args) {
                    ("copied", []) => return Ok((source, indexable)),
                    ("cloned", []) => {
                        self.seal_positions(&source, steps);
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let item_ty = recv_item(self.tcx, env, self.check.expr_ty(recv))
                            .ok_or("cloned item")?;
                        // Iterator::cloned is valid only for Item = &T and
                        // clones exactly T. Do not peel nested references:
                        // cloning &&T copies the shared reference itself, so
                        // it must never dispatch Clone on T.
                        let ty::Ref(_, target_ty, hir::Mutability::Not) = *item_ty.kind() else {
                            return Err("cloned item".into());
                        };
                        if matches!(target_ty.kind(), ty::Ref(_, _, hir::Mutability::Not)) {
                            return Ok((source, indexable));
                        }
                        // Even a Copy parameter cannot be moved out of a
                        // Blood view. Generic parameters and handwritten Clone
                        // implementations therefore use the real Clone witness;
                        // structural inert data can use Blood's deep clone.
                        let dispatch_clone = matches!(target_ty.kind(), ty::Param(_) | ty::Alias(..))
                            || self.handwritten_clone(target_ty);
                        if !dispatch_clone && !self.plain_copy_data(target_ty) {
                            return Err("cloned item".into());
                        }
                        if !dispatch_clone && target_ty.is_primitive() {
                            return Ok((source, indexable));
                        }
                        let cloned =
                            self.unique_local(format!("baCloned{}", x.hir_id.local_id.as_u32()));
                        if dispatch_clone {
                            let clone_trait = self.tcx.lang_items().clone_trait().ok_or("Clone")?;
                            let clone_method = self.tcx.lang_items().clone_fn().ok_or("Clone::clone")?;
                            let mut actual = target_ty;
                            if let ty::Param(param) = actual.kind()
                                && let Some(args) = self.key.args
                            {
                                actual = args
                                    .get(param.index as usize)
                                    .and_then(|arg| arg.as_type())
                                    .unwrap_or(actual)
                                    .peel_refs();
                            }
                            if !actual.has_non_region_param() && self.handwritten_clone(actual) {
                                let supported = self
                                    .program
                                    .concrete_local_witness(clone_trait, actual)
                                    .and_then(|(imp, _)| {
                                        self.tcx
                                            .impl_item_implementor_ids(imp)
                                            .get(&clone_method)
                                            .copied()
                                    })
                                    .and_then(|target| {
                                        self.program
                                            .functions
                                            .get(&crate::program::Key::original(target))
                                    })
                                    .is_some_and(|function| {
                                        function.todo.is_none()
                                            && function.error.is_none()
                                            && function.effects.fails.is_empty()
                                            && function.effects.needs.is_empty()
                                    });
                                if !supported {
                                    return Err("Clone witness implementation".into());
                                }
                            }
                            let witness = self.clone_witness().ok_or("Clone witness")?;
                            steps.push(format!("let {cloned} = {witness}.clone_op({item})"));
                        } else {
                            steps.push(format!("let {cloned} = ({item}).clone()"));
                        }
                        *item = cloned;
                    }
                    ("flat_map", [f]) => {
                        let vec_rows = self.flattened_vec_element(recv, f);
                        if (vec_rows.is_none() && (!indexable || source.starts_with("move ")))
                            || !steps.is_empty()
                            || source.starts_with("mut ")
                        {
                            return Err("flat_map source".into());
                        }
                        if let Some(element) = vec_rows {
                            if !self.program.types.cloneable_data(element) {
                                return Err("flat_map element".into());
                            }
                            self.seal_positions(&source, steps);
                            let n = x.hir_id.local_id.as_u32();
                            let values = self.unique_local(format!("baFlatRows{n}"));
                            let inner = self.unique_local(format!("baFlatRowValue{n}"));
                            let element_ty = self.ty(element)?;
                            setup.push(format!("let {values}: Vec<{element_ty}> = []"));
                            let outer = source.strip_prefix("move ").unwrap_or(&source);
                            setup.push(format!(
                                "for {item} in move {outer} {{
    for {inner} in move {item} {{
        {values}.push({inner})
    }}
}}"
                            ));
                            self.owned_move_items.insert(x.hir_id);
                            return Ok((format!("move {values}"), true));
                        }
                        let Some(source_len) = self.fixed_array_iter_len(recv) else {
                            return Err("flat_map source".into());
                        };
                        let Some((element, width, output_ty)) = self.fixed_bytes_flatmap_callback(f) else {
                            return Err("flat_map callback".into());
                        };
                        if source_len.saturating_mul(width) > 64 {
                            return Err("flat_map length".into());
                        }
                        self.seal_positions(&source, steps);
                        let n = x.hir_id.local_id.as_u32();
                        let values = self.unique_local(format!("baFlatValues{n}"));
                        let mapped = self.unique_local(format!("baFlatMapped{n}"));
                        let element_ty = self.ty(element)?;
                        let array_ty = self.ty(output_ty)?;
                        let callback = self.iterator_callback(f, &[item], setup)?;
                        setup.push(format!("let {values}: Vec<{element_ty}> = []"));
                        let mut lines = vec![format!("let {mapped}: {array_ty} = {callback}")];
                        for index in 0..width {
                            lines.push(format!("{values}.push({mapped}[{index}])"));
                        }
                        setup.push(format!("for {item} in {source} {}", block(&lines)));
                        return Ok((values, true));
                    }
                    ("map", [f]) => {
                        self.seal_positions(&source, steps);
                        let mapped = if self.owned_move_items.contains(&recv.hir_id)
                            && self.moves_pair_key(f)
                        {
                            // The tuple belongs to the consuming loop. Project
                            // the key once, after all shared filter borrows end.
                            self.owned_move_items.insert(x.hir_id);
                            format!("{item}.0")
                        } else if let E::Path(_) = f.kind
                            && let ty::FnDef(fun, params) = *self.check.expr_ty(f).kind()
                            && self.is_option_unwrap(fun)
                        {
                            self.unwrap_option(params.skip_binder().type_at(0), item)?
                        } else {
                            self.iterator_callback(f, &[item], setup)?
                        };
                        *item = format!("baMapped{}", x.hir_id.local_id.as_u32());
                        // An owned mapper may create an empty vector inside a
                        // pair. Blood needs its concrete element type here.
                        if let E::MethodCall(_, set, [], _) = recv.kind
                            && self.local_generic_set(set)
                            && let ty::Closure(_, args) = *self.check.expr_ty(f).kind()
                            && let output = args.as_closure().sig().skip_binder().output()
                            && matches!(output.kind(), ty::Tuple(parts) if parts.len() == 2
                                && self.program.types.vec_element(parts[1]).is_some())
                        {
                            steps.push(format!("let {item}: {} = {mapped}", self.ty(output)?));
                        } else {
                            steps.push(format!("let {item} = {mapped}"));
                        }
                    }
                    ("filter_map", [f]) => {
                        self.seal_positions(&source, steps);
                        let found = match *self.check.expr_ty(f).kind() {
                            ty::Closure(_, parts) => {
                                let sig = parts.as_closure().sig().skip_binder();
                                if sig.inputs().iter().any(|&ty| self.has_interior_borrow(ty)) {
                                    return Err("filter_map input with interior borrow".into());
                                }
                                sig.output()
                            }
                            ty::FnDef(id, args)
                                if matches!(f.kind, E::Path(_))
                                    && (id.is_local()
                                        || self.program.types.imported_functions.contains(&id))
                                    && args
                                        .skip_binder()
                                        .iter()
                                        .all(|arg| arg.as_region().is_some()) =>
                            {
                                normalized_signature(self.tcx, Key::original(id))?.output()
                            }
                            _ => return Err("filter_map callback".into()),
                        };
                        // A successful callback produces a fresh Option. Move
                        // out its payload only for concrete structural data
                        // without loans, interior mutation or user Drop.
                        let plain = self.plain_copy_data(found);
                        if self.program.types.borrowed(found)
                            || (!plain
                                && (found.has_non_region_param()
                                    || found.walk().any(|arg| arg.as_region().is_some())
                                    || !self.program.types.cloneable_data(found)))
                        {
                            return Err("filter_map item".into());
                        }
                        let kept =
                            self.unique_local(format!("baKept{}", x.hir_id.local_id.as_u32()));
                        let some = self.unique_local(format!("{kept}Some"));
                        let result = self.iterator_callback(f, &[item], setup)?;
                        let ty = self.ty(found)?;
                        steps.push(format!("let {kept}Option: {ty} = {result}"));
                        steps.push(format!(
                            "let {kept} = match move {kept}Option {{ .Some({some}) => {some}, .None => continue }}"
                        ));
                        *item = kept;
                    }
                    ("flatten", []) => {
                        self.seal_positions(&source, steps);
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let inner = recv_item(self.tcx, env, self.check.expr_ty(recv))
                            .ok_or("flatten item")?;
                        // Flattening &Option<T> yields &T. Blood can snapshot the
                        // payload only if it has no interior mutation or shared cycle.
                        let types = &self.program.types;
                        // Consuming Vec<Option<T>> transfers the payload itself.
                        // A shared iterator must keep using its snapshot path.
                        let owned = source.starts_with("move ")
                            && self.owned_vec_into_iter(recv).is_some_and(|(_, ty)| ty == inner)
                            && types.option_payload(inner).is_some_and(|ty| {
                                !types.borrowed(ty) && !ty.has_non_region_param()
                                    && !types.is_copy(ty) && types.snapshot_cloneable_data(ty)
                            });
                        let supported = match *inner.kind() {
                            ty::Ref(_, option, hir::Mutability::Not) => types
                                .option_payload(option)
                                .is_some_and(|ty| types.snapshot_cloneable_data(ty)),
                            _ => types.option_payload(inner).is_some() && self.plain_copy_data(inner),
                        };
                        if !supported && !owned {
                            return Err("flatten item".into());
                        }
                        let flat =
                            self.unique_local(format!("baFlat{}", x.hir_id.local_id.as_u32()));
                        let some = self.unique_local(format!("{flat}Some"));
                        if owned {
                            self.owned_move_items.insert(x.hir_id);
                        }
                        let mode = if owned { "move " } else { "" };
                        steps.push(format!(
                            "let {flat} = match {mode}{item} {{ .Some({some}) => {mode}{some}, .None => continue }}"
                        ));
                        *item = flat;
                    }
                    ("filter", [f]) => {
                        self.seal_positions(&source, steps);
                        if self.owned_move_items.contains(&recv.hir_id) {
                            self.owned_move_items.insert(x.hir_id);
                        }
                        steps.push(format!(
                            "if !({}) {{ continue }}",
                            self.iterator_callback(f, &[item], setup)?
                        ));
                    }
                    ("take_while", [f]) => {
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let element = recv_item(self.tcx, env, self.check.expr_ty(recv))
                            .ok_or("take_while item")?;
                        if self.has_interior_borrow(element)
                            || self.type_contains_drop(element)
                            || !self.tcx.type_is_copy_modulo_regions(env, element)
                        {
                            return Err("take_while item".into());
                        }
                        // Downstream skip/take cannot bypass the predicate. The
                        // first rejected item ends the whole consuming loop.
                        self.seal_positions(&source, steps);
                        steps.push(format!(
                            "if !({}) {{ break }}",
                            self.iterator_callback(f, &[item], setup)?
                        ));
                    }
                    ("scan", [init, f]) => {
                        self.seal_positions(&source, steps);
                        let E::Closure(closure) = f.kind else {
                            return Err("scan callback is not a closure".into());
                        };
                        let body = self.tcx.hir_body(closure.body);
                        let ty::Adt(def, types) = self.check.expr_ty(body.value).kind() else {
                            return Err("scan result".into());
                        };
                        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
                            return Err("scan result".into());
                        }
                        let element = types.type_at(0);
                        if !self.plain_copy_data(element) && !matches!(element.kind(), ty::Param(_))
                        {
                            return Err("scan item".into());
                        }
                        let n = x.hir_id.local_id.as_u32();
                        let state = self.unique_local(format!("baScanState{n}"));
                        setup.push(format!(
                            "let {state}: {} = {}",
                            self.ty(self.check.expr_ty(init))?,
                            self.expr(init)?
                        ));
                        let mapped = self.iterator_callback(f, &[&state, item], setup)?;
                        let result = self.unique_local(format!("baScan{n}"));
                        let value = self.unique_local(format!("baScanValue{n}"));
                        steps.push(format!("let {result} = {mapped}"));
                        steps.push(format!(
                            "let {value} = match {result} {{ .Some({value}) => {value}, .None => break }}"
                        ));
                        *item = value;
                    }
                    ("enumerate", []) => {
                        self.seal_positions(&source, steps);
                        let n = x.hir_id.local_id.as_u32();
                        let count = format!("baEnumerate{n}");
                        let pair = format!("baEnumerated{n}");
                        setup.push(format!("let {count}: u64 = 0"));
                        // A pair owns its value, while the loop only lends it.
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let element = recv_item(self.tcx, env, self.check.expr_ty(recv));
                        let text = element.is_some_and(|ty| {
                            let value = ty.peel_refs();
                            value.is_str()
                                || !self.program.types.is_copy(value)
                                    && self.program.types.cloneable_data(ty)
                        });
                        let structural = element.is_some_and(|ty| {
                            let peeled = ty.peel_refs();
                            !peeled.is_primitive()
                                && !peeled.is_str()
                                && self.plain_copy_data(ty)
                        });
                        let value = if let Some(ty) = element
                            && let ty::Ref(_, inner, hir::Mutability::Not) = *ty.kind()
                            && matches!(inner.kind(), ty::Param(_))
                            && self.tcx.type_is_copy_modulo_regions(env, inner)
                        {
                            format!("{}.copy_value({item})", self.copy_witness(inner)?)
                        } else if text || structural {
                            format!("({item}).clone()")
                        } else {
                            item.clone()
                        };
                        steps.push(format!("let {pair} = ({count}, {value})"));
                        // Advance before downstream adapters, even if one rejects the pair.
                        steps.push(format!("{count} += 1"));
                        *item = pair;
                    }
                    ("step_by", [stride]) => {
                        let n = x.hir_id.local_id.as_u32();
                        let step = self.stride(stride, setup)?;
                        let (next, folded) = self.position_len(source, setup, x.hir_id.local_id.as_u32(), |len| {
                            (
                                format!(
                                    "if {len} == 0 {{ 0 }} else {{ (({len} - 1) / {step}) + 1 }}"
                                ),
                                Some(PositionOp::Step(step.clone())),
                            )
                        });
                        source = next;
                        if !folded {
                            let remaining = self.unique_local(format!("baRemaining{n}"));
                            setup.push(format!("let {remaining}: u64 = 0"));
                            steps.push(format!(
                                "if {remaining} > 0 {{\n    {remaining} -= 1\n    continue\n}}\n{remaining} = {step} - 1"
                            ));
                        }
                    }
                    ("take", [count]) => {
                        let n = x.hir_id.local_id.as_u32();
                        let amount = self.unique_local(format!("baTakeCount{n}"));
                        setup.push(format!("let {amount}: u64 = {}", self.expr(count)?));
                        let (next, folded) =
                            self.position_len(source, setup, x.hir_id.local_id.as_u32(), |len| {
                                (
                                    format!("if {len} < {amount} {{ {len} }} else {{ {amount} }}"),
                                    None,
                                )
                            });
                        source = next;
                        if !folded {
                            let remaining = self.unique_local(format!("baTake{n}"));
                            setup.push(format!("let {remaining}: u64 = {amount}"));
                            // Stop before upstream closures run, even if the last
                            // item was rejected by a downstream filter or skip.
                            steps.insert(0, format!("if {remaining} == 0 {{ break }}"));
                            steps.push(format!("{remaining} -= 1"));
                        }
                    }
                    ("skip", [count]) => {
                        let n = x.hir_id.local_id.as_u32();
                        let amount = self.unique_local(format!("baSkipCount{n}"));
                        setup.push(format!("let {amount}: u64 = {}", self.expr(count)?));
                        let (next, folded) =
                            self.position_len(source, setup, x.hir_id.local_id.as_u32(), |len| {
                                (
                                    format!(
                                        "if {amount} >= {len} {{ 0 }} else {{ {len} - {amount} }}"
                                    ),
                                    Some(PositionOp::Skip(amount.clone())),
                                )
                            });
                        source = next;
                        if !folded {
                            let remaining = self.unique_local(format!("baSkip{n}"));
                            setup.push(format!("let {remaining}: u64 = {amount}"));
                            steps.push(format!(
                                "if {remaining} > 0 {{\n    {remaining} -= 1\n    continue\n}}"
                            ));
                        }
                    }
                    ("rev", []) => {
                        let (next, folded) =
                            self.position_len(source, setup, x.hir_id.local_id.as_u32(), |len| {
                                (len.to_string(), Some(PositionOp::Rev(len.to_string())))
                            });
                        source = next;
                        if folded {
                            return Ok((source, false));
                        }
                        // Reversing is lazy in Rust, but direct immutable
                        // collections, characters and finite ranges have no
                        // per-item effects. Materialize those sources exactly;
                        // computed adapters still need reverse pull order.
                        let reversible_range = matches!(
                            self.check.expr_ty(recv).kind(),
                            ty::Adt(def, _)
                                if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                                    || self
                                        .tcx
                                        .is_lang_item(def.did(), crate::LangItem::RangeInclusiveStruct)
                        );
                        let direct_chars = matches!(
                            recv.kind,
                            E::MethodCall(method, _, [], _)
                                if method.ident.name.as_str() == "chars"
                        );
                        // Splitting immutable text into whitespace-separated
                        // pieces is finite and has no per-item effects. Since
                        // SplitWhitespace is double-ended, materializing those
                        // pieces before reversing preserves the pull order.
                        let direct_split_whitespace = matches!(
                            recv.kind,
                            E::MethodCall(method, _, [], _)
                                if method.ident.name.as_str() == "split_whitespace"
                        ) && self
                            .check
                            .type_dependent_def_id(recv.hir_id)
                            .is_some_and(|split| {
                                !split.is_local()
                                    && self.tcx.crate_name(split.krate).as_str() == "core"
                                    && self.tcx.trait_of_assoc(split).is_none()
                            });
                        let reverse_source = self.order_local_source(reverse_input);
                        if (!indexable
                            && !reversible_range
                            && !direct_chars
                            && !direct_split_whitespace
                            && reverse_source.is_none())
                            || source.starts_with("mut ")
                        {
                            return Err("rev source".into());
                        }
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        // The buffer holds source items; maps run while it is
                        // read back, so their output type is not its type.
                        let item_ty = recv_item(
                            self.tcx,
                            env,
                            self.check.expr_ty(reverse_source.unwrap_or(recv)),
                        )
                        .ok_or("rev item")?;
                        if !self.plain_copy_data(item_ty) {
                            // Shared elements of a plain place are read in
                            // place, back to front, without a snapshot.
                            let place = source.chars().all(|c| c.is_alphanumeric() || c == '_' || c == '.')
                                && !source.contains("..");
                            if !indexable
                                || !place
                                || !steps.is_empty()
                                || !matches!(item_ty.kind(), ty::Ref(_, _, hir::Mutability::Not))
                            {
                                return Err("rev item".into());
                            }
                            let n = x.hir_id.local_id.as_u32();
                            let len = self.unique_local(format!("baRevLen{n}"));
                            let token = self.unique_local(format!("baRevIndex{n}"));
                            let value = self.unique_local(format!("baRevItem{n}"));
                            setup.push(format!("let {len}: u64 = {source}.len()"));
                            steps.push(format!("let {value} = {source}[{token}]"));
                            let ordinal = std::mem::replace(item, value);
                            let source = format!("0..{len}");
                            self.pipeline_positions.insert(
                                source.clone(),
                                PipelinePosition {
                                    len: len.clone(),
                                    ops: vec![PositionOp::Rev(len)],
                                    token,
                                    ordinal,
                                },
                            );
                            return Ok((source, false));
                        }
                        let n = x.hir_id.local_id.as_u32();
                        let values = self.unique_local(format!("baRevValues{n}"));
                        let value = self.unique_local(format!("baRevValue{n}"));
                        let mapped = self.ty(item_ty)?;
                        setup.push(format!("let {values}: Vec<{mapped}> = []"));
                        let mut materialize = Vec::new();
                        let mut loop_value = value.clone();
                        let mut produced = value.clone();
                        if let Some(sealed) = self.sealed_positions.get(&source).cloned()
                            && sealed.construction_len <= steps.len()
                        {
                            materialize = steps.drain(..sealed.construction_len).collect();
                            if let Some(last) = materialize.last()
                                && let Some(rest) = last.trim_start().strip_prefix("let ")
                                && let Some(name) =
                                    rest.split(|c: char| c == ' ' || c == '=').next()
                            {
                                produced = name.to_string();
                                loop_value = sealed.ordinal.clone();
                                steps.insert(0, format!("let {produced} = {}", sealed.ordinal));
                            }
                        }
                        let pushed = if item_ty.is_char() {
                            let converted = self.unique_local(format!("baRevConverted{n}"));
                            format!(
                                "let {converted}: {mapped} = {produced}\n    {values}.push({converted})"
                            )
                        } else if item_ty.is_primitive() {
                            format!("{values}.push({produced})")
                        } else {
                            format!("{values}.push({produced}.clone())")
                        };
                        materialize.push(pushed);
                        setup.push(format!(
                            "for {loop_value} in {source} {}",
                            block(&materialize)
                        ));
                        setup.push(format!("{values}.reverse()"));
                        return Ok((values, !direct_chars));
                    }
                    ("zip", [other]) => {
                        let left_positional = self.pipeline_positions.get(&source).cloned();
                        self.seal_positions(&source, steps);
                        let left_ordinal = left_positional
                            .as_ref()
                            .map(|positional| positional.ordinal.clone())
                            .or_else(|| {
                                self.sealed_positions
                                    .get(&source)
                                    .map(|sealed| sealed.ordinal.clone())
                            });
                        // The infinite suffix never shortens the left iterator.
                        // Keep its steps intact and index the prefix by the loop
                        // ordinal, even for a reversed or strided left input.
                        if let Some(ordinal) = left_ordinal.as_ref().or(nested_zip.as_ref())
                            && source.starts_with("0..")
                            && !steps.iter().any(|s| s.contains("continue") || s.contains("break"))
                            && let Some(value) = self.padded_zip_item(other, ordinal, setup)?
                        {
                            self.sealed_positions.remove(&source);
                            let pair = self.unique_local(format!(
                                "baZipPair{}",
                                x.hir_id.local_id.as_u32()
                            ));
                            steps.push(format!("let {pair} = ({item}, {value})"));
                            *item = pair;
                            return Ok((source, false));
                        }
                        if let Some(ordinal) = left_ordinal
                            && let Some(left_len) = source.strip_prefix("0..")
                            && !steps
                                .iter()
                                .any(|line| line.contains("continue") || line.contains("break"))
                        {
                            let left_len = left_len.to_string();
                            let left_value = item.clone();
                            let left_lines = std::mem::take(steps);
                            let n = x.hir_id.local_id.as_u32();
                            let len = format!("baZipLen{n}");
                            let pair = format!("baZipPair{n}");
                            let mut right_steps = Vec::new();
                            let mut right_value = ordinal.clone();
                            let right_chars = left_positional
                                .is_some()
                                .then(|| self.direct_chars_receiver(other))
                                .flatten();
                            let (right, right_indexable) = if right_chars.is_some() {
                                (String::new(), false)
                            } else {
                                self.pipeline_mode(
                                    other,
                                    true,
                                    setup,
                                    &mut right_steps,
                                    &mut right_value,
                                    true,
                                )?
                            };
                            let right_positional = self.pipeline_positions.get(&right).cloned();
                            self.seal_positions(&right, &mut right_steps);
                            let right_ordinal = right_positional
                                .as_ref()
                                .map(|positional| positional.ordinal.clone())
                                .or_else(|| {
                                    self.sealed_positions
                                        .get(&right)
                                        .map(|sealed| sealed.ordinal.clone())
                                });
                            let (right_len, right_lines) = if let Some(text) = right_chars {
                                let text_name = self.unique_local(format!("baZipRightText{n}"));
                                let values = self.unique_local(format!("baZipRightValues{n}"));
                                let raw = self.unique_local(format!("baZipChar{n}"));
                                let scalar = self.unique_local(format!("baZipScalar{n}"));
                                setup.push(format!(
                                    "let {text_name}: str = ({}).clone()",
                                    self.expr(text)?
                                ));
                                setup.push(format!("let {values}: Vec<u32> = []"));
                                setup.push(format!(
                                    "for {raw} in std.text.chars({text_name}) {{\n    let {scalar}: u32 = {raw}\n    {values}.push({scalar})\n}}"
                                ));
                                right_value = format!("{values}[{ordinal}]");
                                (format!("{values}.len()"), Vec::new())
                            } else if let Some(right_ordinal) = right_ordinal
                                && right_ordinal == ordinal
                                && let Some(right_len) = right.strip_prefix("0..")
                                && !right_steps
                                    .iter()
                                    .any(|line| line.contains("continue") || line.contains("break"))
                            {
                                (right_len.to_string(), right_steps)
                            } else if right_indexable && right_steps.is_empty() {
                                right_value = format!("{right}[{ordinal}]");
                                (format!("{right}.len()"), Vec::new())
                            } else {
                                return Err("zip iterable".into());
                            };
                            setup.push(format!(
                                "let {len} = if {left_len} < {right_len} {{ {left_len} }} else {{ {right_len} }}"
                            ));
                            steps.extend(left_lines);
                            steps.extend(right_lines);
                            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                            let pair_ty = recv_item(self.tcx, env, self.check.expr_ty(x));
                            let part = |index: usize, value: String| {
                                let owned = match pair_ty.map(|ty| ty.kind()) {
                                    Some(ty::Tuple(parts)) => {
                                        let ty = parts[index].peel_refs();
                                        !self.program.types.is_copy(ty)
                                            && self.program.types.cloneable_data(ty)
                                    }
                                    _ => false,
                                };
                                if owned {
                                    format!("({value}).clone()")
                                } else {
                                    value
                                }
                            };
                            steps.push(format!(
                                "let {pair} = ({}, {})",
                                part(0, left_value),
                                part(1, right_value)
                            ));
                            *item = pair;
                            return Ok((format!("0..{len}"), false));
                        }
                        if !indexable {
                            return Err("zip source".into());
                        }
                        let left = source;
                        let n = x.hir_id.local_id.as_u32();
                        let len = format!("baZipLen{n}");
                        let left_item = format!("baZipLeft{n}");
                        let right_item = format!("baZipRight{n}");
                        let pair = format!("baZipPair{n}");
                        let mut adapted = None;
                        if let E::MethodCall(_, inner, [f], _) = other.kind
                            && let Some(map_id) = self.check.type_dependent_def_id(other.hir_id)
                            && self.tcx.item_name(map_id).as_str() == "map"
                            && self.tcx.trait_of_assoc(map_id).is_some_and(|tr| {
                                self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                            })
                        {
                            let mut inner_steps = Vec::new();
                            let mut inner_item = format!("baZipInner{n}");
                            if let Ok((right_source, true)) =
                                self.pipeline(inner, true, setup, &mut inner_steps, &mut inner_item)
                                && inner_steps.is_empty()
                            {
                                let raw = format!("baZipRightRaw{n}");
                                let mut lines =
                                    vec![format!("let {raw} = ({right_source}[{item}]).clone()")];
                                let mapped = self.iterator_callback(f, &[&raw], setup)?;
                                lines.push(format!("let {right_item} = {mapped}"));
                                adapted = Some((right_source, lines));
                            }
                        }
                        if adapted.is_none()
                            && let Some(text) = self.direct_chars_receiver(other)
                        {
                            let text_name = self.unique_local(format!("baZipRightText{n}"));
                            let values = self.unique_local(format!("baZipRightValues{n}"));
                            let raw = self.unique_local(format!("baZipChar{n}"));
                            let scalar = self.unique_local(format!("baZipScalar{n}"));
                            setup.push(format!(
                                "let {text_name}: str = ({}).clone()",
                                self.expr(text)?
                            ));
                            setup.push(format!("let {values}: Vec<u32> = []"));
                            setup.push(format!(
                                "for {raw} in std.text.chars({text_name}) {{\n    let {scalar}: u32 = {raw}\n    {values}.push({scalar})\n}}"
                            ));
                            adapted = Some((
                                values,
                                vec![format!("let {right_item} = {{right_source}}[{item}]")],
                            ));
                        }
                        if let Some((right, mut right_lines)) = adapted {
                            setup.push(format!(
                                "let {len} = if {left}.len() < {right}.len() {{ {left}.len() }} else {{ {right}.len() }}"
                            ));
                            steps.push(format!("let {left_item} = ({left}[{item}]).clone()"));
                            for line in right_lines.drain(..) {
                                steps.push(line.replace("{right_source}", &right));
                            }
                            steps.push(format!("let {pair} = ({left_item}, {right_item})"));
                            *item = pair;
                            return Ok((format!("0..{len}"), false));
                        }
                        let (right, indexable) = self.pipeline(other, true, setup, steps, item)?;
                        self.seal_positions(&right, steps);
                        if !indexable {
                            return Err("zip iterable".into());
                        }
                        // Direct collections have no per-item effects. A shared
                        // index is valid up to the shorter collection's length.
                        setup.push(format!(
                            "let {len} = if {left}.len() < {right}.len() {{ {left}.len() }} else {{ {right}.len() }}"
                        ));
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let pair_ty = recv_item(self.tcx, env, self.check.expr_ty(x));
                        let part = |index: usize, value: String| {
                            let owned = match pair_ty.map(|ty| ty.kind()) {
                                Some(ty::Tuple(parts)) => {
                                    let ty = parts[index].peel_refs();
                                    !self.program.types.is_copy(ty)
                                        && self.program.types.cloneable_data(ty)
                                }
                                _ => false,
                            };
                            if owned {
                                format!("{value}.clone()")
                            } else {
                                value
                            }
                        };
                        steps.push(format!(
                            "let {left_item} = {}",
                            part(0, format!("{left}[{item}]"))
                        ));
                        steps.push(format!(
                            "let {right_item} = {}",
                            part(1, format!("{right}[{item}]"))
                        ));
                        steps.push(format!("let {pair} = ({left_item}, {right_item})"));
                        *item = pair;
                        return Ok((format!("0..{len}"), false));
                    }
                    _ => return Err(format!("iterator adapter {op}")),
                }
                return Ok((source, false));
            }
        }
        if self.stream_item(self.check.expr_ty(x)).is_some() {
            // A borrowed adapter could leave items for a later use.
            if !matches!(x.kind, E::Path(_)) || !self.check.expr_adjustments(x).is_empty() {
                return Err("borrowed iterator parameter".into());
            }
            return Ok((self.expr(x)?, true));
        }
        let ty = self.check.expr_ty(x).peel_refs();
        if let Some((start, end, inclusive)) = self.range_bounds(x, setup)? {
            if prefer_indexed
                && !inclusive
                && let ty::Adt(_, args) = ty.kind()
                && {
                    let element = args.type_at(0);
                    matches!(element.kind(), ty::Uint(_))
                        && !wide_int(element)
                }
            {
                let element = args.type_at(0);
                let element_ty = self.ty(element)?;
                let n = x.hir_id.local_id.as_u32();
                let len = self.unique_local(format!("baRangeLen{n}"));
                let span = format!("if {start} >= {end} {{ 0 }} else {{ {end} - {start} }}");
                let span = if element_ty == "u64" {
                    span
                } else {
                    format!("({span}).to_u64()")
                };
                setup.push(format!("let {len}: u64 = {span}"));
                let token = self.unique_local(format!("baRangeIndex{n}"));
                let ordinal = item.clone();
                let value = self.unique_local(format!("baRangeValue{n}"));
                let offset = if element_ty == "u64" {
                    token.clone()
                } else {
                    format!("{token}.to_{element_ty}()")
                };
                steps.push(format!("let {value} = {start} + {offset}"));
                *item = value;
                let indexed = format!("0..{len}");
                self.pipeline_positions.insert(
                    indexed.clone(),
                    PipelinePosition {
                        len,
                        ops: Vec::new(),
                        token,
                        ordinal,
                    },
                );
                return Ok((indexed, false));
            }
            let op = if inclusive { "..=" } else { ".." };
            return Ok((format!("{start}{op}{end}"), false));
        }
        if ty.is_array()
            || ty.is_slice()
            || ty
                .ty_adt_def()
                .is_some_and(|def| {
                    self.tcx.is_diagnostic_item(sym::Vec, def.did())
                        || self
                            .tcx
                            .is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                        || self
                            .tcx
                            .is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did())
                })
        {
            let mode = if matches!(
                self.check.expr_ty(x).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                "mut "
            } else {
                ""
            };
            if !mode.is_empty() && self.contains_partial_slice(x) {
                let view = self.mutable_subslice_view(x, setup)?
                    .ok_or("mutable iteration over partial slice")?;
                return Ok((format!("mut {view}"), false));
            }
            // Bind the owned input once, even when evaluating it has effects.
            // The move loop yields owned elements in order and releases the
            // remaining tail on early exit. An owned symbolic array parameter
            // uses the same consuming Vec representation; its length guard is
            // emitted at the function boundary.
            let owned_collection = match self.check.expr_ty(x).kind() {
                ty::Array(element, _) if self.owned_array_input(x).is_some() => Some((*element, true)),
                ty::Adt(def, args) => Some((args.type_at(0), self.tcx.is_diagnostic_item(sym::Vec, def.did()))),
                _ => None,
            };
            if let Some((element, vector)) = owned_collection
                && !self.check.expr_ty_adjusted(x).is_ref()
                && (!self.program.types.is_copy(element)
                    || (!prefer_indexed && element.has_param()))
            {
                if vector {
                    // A Vec of shared parameter references already stores
                    // snapshots of T under the translated Copy bound. Move
                    // those snapshots without invoking a Clone witness.
                    let shared_copy = matches!(element.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                        if matches!(inner.kind(), ty::Param(p)
                            if self.program.functions[&self.key].copies.contains(&p.index)))
                        && self.program.types.vec_element(self.check.expr_ty(x)) == Some(element)
                        && self.program.types.snapshot_ref(element);
                    if !matches!(element.kind(), ty::Param(_))
                        && !shared_copy && !self.owned_vector_element(element)
                    {
                        return Err("owned Vec iteration element".into());
                    }
                } else if self.program.types.borrowed(element) {
                    return Err("owned collection iteration with borrowed elements".into());
                }
                let source = self.collection(x, true, setup)?;
                // zip and reverse need the original random-access storage.
                // They snapshot each selected element before consuming it.
                if prefer_indexed && !element.has_param()
                    && self.program.types.snapshot_cloneable_data(element)
                {
                    return Ok((source, true));
                }
                return Ok((format!("move {source}"), false));
            }
            let source = self.collection(x, before_args, setup)?;
            return Ok((format!("{mode}{source}"), mode.is_empty()));
        }
        // `for pair in &ordered_map` is the same ascending shared iteration
        // as iter(); owned inert snapshots may use the same representation
        // because consuming the detached copy is unobservable.
        if self.program.types.tree_map(ty) {
            return self.ordered_map_iter_source(x, "iter", before_args, setup, steps, item);
        }
        // `for pair in &map` and `for key in &set` iterate the container
        // through the shared IntoIterator impl without naming a method.
        if self.program.types.hash_map(ty) || self.program.types.hash_set(ty) {
            if self.hash_reduce == 0 {
                if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, owner) = x.kind {
                    if self.local_generic_set(owner) {
                        return self.generic_set_visit(owner, setup, item);
                    }
                    return self.local_hash_visit(owner, setup, steps, item);
                }
                return Err("hash iteration order".into());
            }
            let is_map = self.program.types.hash_map(ty);
            let ty::Adt(_, cargs) = ty.kind() else {
                return Err("hash iterator shape".into());
            };
            let key_ty = cargs.type_at(0);
            let numeric_zero = |ty: ty::Ty<'tcx>| ty.is_bool() || ty.is_numeric();
            if !self.program.types.is_copy(key_ty)
                && !self.program.types.cloneable_data(key_ty)
            {
                return Err("hash iterator key".into());
            }
            if matches!(self.hash_reduce, 2 | 3) {
                // A direct map iteration yields pairs, which the admitted
                // terminals never accept; sets yield their only component.
                if is_map {
                    return Err("hash reduce item".into());
                }
                if self.hash_reduce == 2 && !matches!(key_ty.kind(), ty::Uint(_)) {
                    return Err("hash reduce item".into());
                }
                if self.hash_reduce == 3
                    && !matches!(key_ty.kind(), ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool)
                {
                    return Err("hash reduce item".into());
                }
            }
            let mut inner = x;
            while let E::AddrOf(_, hir::Mutability::Not, next) = inner.kind {
                inner = next;
            }
            let mut place = inner;
            loop {
                match place.kind {
                    E::Path(_) => break,
                    E::Field(next, _) => place = next,
                    _ => return Err("hash iterator receiver".into()),
                }
            }
            let base = self.expr(inner)?;
            let n = x.hir_id.local_id.as_u32();
            let view = if is_map { "keys_view" } else { "items_view" };
            let source = format!("{base}.{view}()");
            if !is_map {
                return Ok((source, false));
            }
            let value_ty = cargs.type_at(1);
            let value_default = if numeric_zero(value_ty) {
                true
            } else {
                matches!(value_ty.kind(), ty::Char)
                    || matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
                    || matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_diagnostic_item(sym::Vec, def.did()))
                    || matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
            };
            if !self.program.types.is_copy(value_ty)
                && !(self.program.types.cloneable_data(value_ty) && value_default)
            {
                return Err("hash iterator value".into());
            }
            let key = self.unique_local(format!("baHashKey{n}"));
            if self.program.types.is_copy(key_ty) {
                steps.push(format!("let {key} = {item}"));
            } else {
                steps.push(format!("let {key} = ({item}).clone()"));
            }
            let zero_value = if value_ty.is_bool() {
                "false".to_owned()
            } else if value_ty.is_numeric() {
                format!("0{}", self.ty(value_ty)?)
            } else if matches!(value_ty.kind(), ty::Char) {
                "0u32".to_owned()
            } else if matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String)) {
                "\"\"".to_owned()
            } else if matches!(value_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)) {
                format!("{}.None", self.ty(value_ty)?)
            } else {
                "[]".to_owned()
            };
            let value = self.unique_local(format!("baHashValue{n}"));
            steps.push(format!(
                "let {value}: {} = ({base}.lookup({key})).unwrap_or({zero_value})",
                self.ty(value_ty)?
            ));
            let pair = self.unique_local(format!("baHashPair{n}"));
            steps.push(format!("let {pair} = ({key}, {value})"));
            *item = pair;
            return Ok((source, false));
        }
        if !prefer_indexed && let Some(element) = self.program.types.slice_iter_element(ty) {
            // Only an owned cursor can be consumed as its remaining slice.
            // Explicit and implicit reborrows must advance the original
            // cursor even if the consumer stops at the first match.
            if source_ty != ty || self.check.expr_ty_adjusted(x) != ty {
                return Err("borrowed slice cursor needs writeback".into());
            }
            let generic_copy = matches!(element.kind(), ty::Param(_))
                && self.tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(self.tcx, self.id), element);
            if wide_int(element) || (!self.program.types.slice_snapshot_element(element) && !generic_copy) {
                return Err("slice cursor element".into());
            }
            let n = x.hir_id.local_id.as_u32();
            let cursor = self.unique_local(format!("baSliceCursorValue{n}"));
            setup.push(format!(
                "let {cursor}: (Vec<{}>, (u64, u64)) = {}",
                self.ty(element)?,
                self.expr(x)?
            ));
            return Ok((format!("({cursor}.0)[{cursor}.1.0..{cursor}.1.1]"), false));
        }
        Err(format!("iterator source {ty}"))
    }


    // Structural Iterator::eq for opaque inputs. The default engine polls
    // the left iterator first on every round and the right one inside; when
    // the left exhausts cleanly a single extra right poll decides equality.
    // Reduction overrides on the left type would reroute the engine, so
    // eq, try_fold and try_for_each are deferred to instantiation validation
    // exactly like the fused reductions. The TrustedLen specialization only
    // differs in observable poll counts, never in the result; instantiation
    // validation refuses types carrying the marker.
    pub(super) fn opaque_eq_machine(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        other: &'tcx Expr<'tcx>,
        method: DefId,
    ) -> Result<Option<String>, String> {
        let peel = |expr: &'tcx Expr<'tcx>| -> Option<(&'tcx Expr<'tcx>, ty::ParamTy)> {
            // Either a bare parameter path or its into_iter conversion.
            if matches!(expr.kind, E::Path(_))
                && let ty::Param(param) = self.check.expr_ty(expr).kind()
            {
                return Some((expr, *param));
            }
            if let E::MethodCall(_, inner, [], _) = expr.kind
                && self.check.expr_adjustments(inner).is_empty()
                && let Some(conversion) = self.check.type_dependent_def_id(expr.hir_id)
                && self.tcx.item_name(conversion).as_str() == "into_iter"
                && self
                    .tcx
                    .trait_of_assoc(conversion)
                    .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::IntoIterator, tr))
                && matches!(inner.kind, E::Path(_))
                && let ty::Param(param) = self.check.expr_ty(inner).kind()
            {
                return Some((inner, *param));
            }
            None
        };
        let Some((left, left_param)) = peel(receiver) else {
            return Ok(None);
        };
        let Some((right, right_param)) = peel(other) else {
            return Ok(None);
        };
        if !self.check.expr_adjustments(other).is_empty() {
            return Ok(None);
        }
        let iterator = self.tcx.lang_items().iterator_trait().ok_or("iterator")?;
        // Defer the reduction-override proofs on the left type. The right
        // side is only ever polled through next, so no reduction of it is
        // observable.
        for name in ["try_fold", "try_for_each", "eq_by"] {
            let Some(reduction) = self
                .tcx
                .associated_items(iterator)
                .in_definition_order()
                .find(|item| item.name().as_str() == name)
            else {
                return Ok(None);
            };
            self.default_reductions.insert((reduction.def_id, left_param.index));
        }
        self.default_reductions.insert((method, left_param.index));
        // The TrustedLen specialization needs both sides marked. Reduction
        // overrides on the right are never observable — the right cursor is
        // polled through next alone. The ne entry is a pure marker: the
        // instantiation entries are deduplicated, so two eq entries for the
        // same concrete type would collapse into one and the pair check
        // could never fire. A right-side ne override is never observable
        // either, so the only cost is refusing right-side ne-overriding
        // types, conservative and sound.
        if let Some(ne) = self
            .tcx
            .associated_items(iterator)
            .in_definition_order()
            .find(|item| item.name().as_str() == "ne")
        {
            self.default_reductions.insert((ne.def_id, right_param.index));
        }
        // The cross equality witness requires the exact caller bound.
        let eq_trait = self.tcx.lang_items().get(crate::LangItem::PartialEq).ok_or("PartialEq")?;
        let owner = self.tcx.get_diagnostic_item(sym::IntoIterator).ok_or("IntoIterator")?;
        let into_iter_assoc = self
            .tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "IntoIter")
            .map(|item| item.def_id)
            .ok_or("IntoIterator::IntoIter")?;
        let left_ty = self.check.expr_ty(left);
        let right_ty = self.check.expr_ty(right);
        let left_args = self.tcx.mk_args(&[left_ty.into()]);
        let right_args = self.tcx.mk_args(&[right_ty.into()]);
        let left_iterator_ty = Ty::new_projection(self.tcx, ty::IsRigid::No, into_iter_assoc, left_args);
        let right_iterator_ty = Ty::new_projection(self.tcx, ty::IsRigid::No, into_iter_assoc, right_args);
        // IntoIterator::Item is the direct projection on the parameter;
        // the nested Iterator::Item-of-IntoIter spelling has no witness
        // representation. Rustc equates them through the blanket impl.
        let item_assoc = self
            .tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "Item")
            .map(|item| item.def_id)
            .ok_or("IntoIterator::Item")?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let left_item = Ty::new_projection(self.tcx, ty::IsRigid::Yes, item_assoc, left_args);
        let right_item = Ty::new_projection(self.tcx, ty::IsRigid::Yes, item_assoc, right_args);
        let left_raw = ty::EarlyBinder::bind(self.tcx, left_item).instantiate_identity();
        let left_normal = self
            .tcx
            .try_normalize_erasing_regions(env, left_raw)
            .unwrap_or(left_item);
        let right_raw = ty::EarlyBinder::bind(self.tcx, right_item).instantiate_identity();
        let right_normal = self
            .tcx
            .try_normalize_erasing_regions(env, right_raw)
            .unwrap_or(right_item);
        // The witness itself stays generic: instantiation creates the
        // concrete rows. Normalization is only for the caller-bound check,
        // where rustc hands back the reduced equality predicate.
        let witness_args = self.tcx.mk_args(&[left_item.into(), right_item.into()]);
        let verify_args = self.tcx.mk_args(&[left_normal.into(), right_normal.into()]);
        let verified = self.tcx.param_env(self.id).caller_bounds().any(|clause| {
            clause.as_trait_clause().is_some_and(|bound| {
                let bound = bound.skip_binder();
                bound.def_id() == eq_trait && bound.trait_ref.args == verify_args
            })
        });
        if !verified {
            return Err("cross equality bound".into());
        }
        // Simplified first step: both item types must normalize to the same
        // concrete primitive scalar. Blood primitive equality is then exact
        // for the Rust PartialEq of these types and no cross witness is
        // needed in the signature. Parametric or user-typed items keep the
        // honest TODO: the witness row demand has no representation when the
        // Item bindings are concrete.
        let primitive_items = left_normal == right_normal
            && (left_normal.is_integral() && !crate::types::wide_int(left_normal)
                || left_normal.is_bool()
                || left_normal.is_char());
        // Parametric items stay projections after normalization: the cross
        // witness is generic and the signature carries the synthetic Item
        // parameters it needs. Concrete user types have no representation
        // for the demand, so they stay an honest TODO.
        let parametric_items = left_normal == left_item && right_normal == right_item;
        if !primitive_items && !parametric_items {
            return Err("eq item witness".into());
        }
        if parametric_items && !primitive_items {
            self.method_witnesses.push((rustc_span::Symbol::intern("BaCrossPartialEq"), witness_args));
            self.program.types.witness_declarations.borrow_mut().insert(
                "BaCrossPartialEq".into(),
                "pub trait BaCrossPartialEq<Rhs> {\n    fn eq(arg0: Self, arg1: Rhs) -> bool\n}".into(),
            );
        }
        // Witness demand: the conversion needs IntoIterator on each input,
        // the polls need Iterator on each projection. Without propagation the
        // signature emitter never declares the symbolic IntoIter generics.
        // The cursor locals need explicit projection types in the emitted
        // body, but signatures only register projection names they mention.
        // IntoIter is implied by the IntoIterator bound, so declare both
        // names here exactly as the signature emitter would.
        self.register_into_iter_witness_operation();
        for param in [left_param, right_param] {
            let name = crate::types::projection_name(
                self.tcx,
                crate::types::projection_owner_name(param.name, param.index),
                into_iter_assoc,
            );
            self.program.types.projections.borrow_mut().insert(name);
        }
        let n = left.hir_id.local_id.as_u32();
        let left_input = self.expr(left)?;
        let right_input = self.expr(right)?;
        let left_impl = type_param_name(left_param.name, left_param.index);
        let right_impl = type_param_name(right_param.name, right_param.index);
        let owner_name = crate::types::trait_name(self.tcx, owner);
        let mut setup = Vec::new();
        let left_initial = format!("{owner_name}.into_iter<{left_impl}>(move {left_input})");
        let Some(left_poll) = self.opaque_iterator_state(left_ty, left_iterator_ty, left_initial, left.hir_id, &mut setup)? else {
            return Err("eq left cursor".into());
        };
        let right_initial = format!("{owner_name}.into_iter<{right_impl}>(move {right_input})");
        let Some(right_poll) = self.opaque_iterator_state(right_ty, right_iterator_ty, right_initial, right.hir_id, &mut setup)? else {
            return Err("eq right cursor".into());
        };
        let x = self.unique_local(format!("baEqLeft{n}"));
        let y = self.unique_local(format!("baEqRight{n}"));
        let extra = self.unique_local(format!("baEqExtra{n}"));
        let acc = self.unique_local(format!("baEqMatch{n}"));
        let left_poll_some = left_poll.replace("{state}", "");
        let right_poll_some = right_poll.replace("{state}", "");
        let _ = (left_poll_some, right_poll_some);
        // opaque_iterator_state returns the poll template embedding the
        // cursor local; use it directly.
        let comparison = if parametric_items && !primitive_items {
            format!("(BaCrossPartialEq.eq({x}, {y})) == false")
        } else {
            format!("{x} != {y}")
        };
        let body = format!(
            "{{ {setup} let {acc}: bool = false\nwhile true {{\n    match {left_poll} {{\n        .Some({x}) => {{\n            match {right_poll} {{\n                .Some({y}) => {{\n                    if {comparison} {{ break }}\n                }},\n                .None => break\n            }}\n        }},\n        .None => {{\n            match {right_poll} {{\n                .Some({extra}) => {{ {acc} = false }},\n                .None => {{ {acc} = true }}\n            }}\n            break\n        }}\n    }}\n}}\n{acc} }}",
            setup = setup.join("\n    ") + "\n    ",
            left_poll = left_poll,
            right_poll = right_poll,
            comparison = comparison,
        );
        Ok(Some(body))
    }

    // Build the mutable state for a generic IntoIterator input when the
    // consuming algorithm itself knows that iteration starts with into_iter.
    // Unlike opaque_map_pipeline, the source expression is bare: no explicit
    // into_iter call exists in HIR because that call belongs to the consuming
    // implementation being inlined semantically.
    pub(super) fn opaque_iterator_source(
        &mut self,
        source: &'tcx Expr<'tcx>,
        source_ty: Ty<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        if !matches!(source.kind, E::Path(_)) {
            return Ok(None);
        }
        let ty::Param(param) = source_ty.kind() else {
            return Ok(None);
        };
        let owner = self
            .tcx
            .get_diagnostic_item(sym::IntoIterator)
            .ok_or("IntoIterator")?;
        let into_iter_assoc = self
            .tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "IntoIter")
            .map(|item| item.def_id)
            .ok_or("IntoIterator::IntoIter")?;
        let args = self.tcx.mk_args(&[source_ty.into()]);
        let iterator_ty = Ty::new_projection(self.tcx, ty::IsRigid::No, into_iter_assoc, args);
        let input = self.expr(source)?;
        let owner_name = crate::types::trait_name(self.tcx, owner);
        let implementor = type_param_name(param.name, param.index);
        let initial = format!("{owner_name}.into_iter<{implementor}>(move {input})");
        self.opaque_iterator_state(source_ty, iterator_ty, initial, source.hir_id, setup)
    }

    fn opaque_iterator_state(
        &mut self,
        source_ty: Ty<'tcx>,
        iterator_ty: Ty<'tcx>,
        initial: String,
        site: hir::HirId,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let suffix = site.local_id.as_u32();
        let state = self.unique_local(format!("baOpaqueIterator{suffix}"));
        let Some(next) = self.projected_iterator_poll(source_ty, iterator_ty, &state)? else {
            return Ok(None);
        };
        let state_ty = self.ty(iterator_ty)?;
        setup.push(format!("let {state}: {state_ty} = {initial}"));
        Ok(Some(next))
    }

    // Reborrow the same projected cursor. The into_iter_next witness
    // admits only Iterator impls with no provided method overrides, so
    // by_ref, try_for_each and try_fold all have their default semantics.
    pub(super) fn projected_reborrow(
        &self,
        call: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let E::MethodCall(_, base, [], _) = recv.kind else { return None };
        let ty = self.check.expr_ty(base);
        let ty::Alias(_, alias) = ty.kind() else { return None };
        let ty::AliasTyKind::Projection { def_id } = alias.kind else { return None };
        let owner = self.tcx.parent(def_id);
        let ty::Param(source) = alias.args.type_at(0).kind() else { return None };
        // The blanket IntoIterator witness supplies into_iter_next only
        // alongside into_iter. A projected parameter alone proves neither.
        let key = self.expr_local(base)?;
        let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(key) else { return None };
        let init = self.direct_opaque_into_call(local.init?)?;
        (self.iterator_method(call, "try_for_each")
            && self.iterator_method(recv, "by_ref")
            && matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::MUT, id, _, None) if id == key)
            && self.check.expr_ty(init) == ty
            && self.check.node_args(init.hir_id).type_at(0) == alias.args.type_at(0)
            && self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
            && self.program.functions[&self.key].traits.contains(&(owner, source.index))
            && self.tcx.item_name(def_id).as_str() == "IntoIter"
            && self.check.node_args(recv.hir_id).type_at(0) == ty
            && self.check.node_args(call.hir_id).type_at(0) == ty
            && matches!(self.check.expr_ty(recv).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == ty))
            .then_some((base, alias.args.type_at(0)))
    }

    fn projected_iterator_poll(
        &mut self,
        source_ty: Ty<'tcx>,
        iterator_ty: Ty<'tcx>,
        state: &str,
    ) -> Result<Option<String>, String> {
        let ty::Param(param) = source_ty.kind() else {
            return Ok(None);
        };
        let ty::Alias(_, alias) = iterator_ty.kind() else {
            return Ok(None);
        };
        let ty::AliasTyKind::Projection { def_id: into_iter_assoc } = alias.kind else {
            return Ok(None);
        };
        let owner = self.tcx.parent(into_iter_assoc);
        if !self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
            || self.tcx.item_name(into_iter_assoc).as_str() != "IntoIter"
            || alias.args.type_at(0) != source_ty
        {
            return Ok(None);
        }
        let args = alias.args;
        let iterator_trait = self.tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        let Some(next) = self
            .tcx
            .associated_items(iterator_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "next")
        else {
            return Ok(None);
        };
        let projection = (into_iter_assoc, args);
        if !self.operations.iter().any(|operation| {
            operation.owner == owner
                && operation.method == next.def_id
                && operation.projection == Some(projection)
        }) {
            self.operations.push(Operation {
                owner,
                method: next.def_id,
                name: "into_iter_next".into(),
                declaration: "fn into_iter_next(mut arg0: Self_IntoIter) -> Option<Self_Item>"
                    .into(),
                result: "Option<Self_Item>".into(),
                arg_count: 1,
                fallible: false,
                error_value: false,
                constant: false,
                projection: Some(projection),
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
        }
        let owner_name = crate::types::trait_name(self.tcx, owner);
        let implementor = type_param_name(param.name, param.index);
        Ok(Some(format!("{owner_name}.into_iter_next<{implementor}>(mut {state})")))
    }

    pub(super) fn ordered_map_item(&self, key: Ty<'tcx>, value: Ty<'tcx>, element: Ty<'tcx>) -> bool {
        let ty::Tuple(fields) = element.kind() else {
            return false;
        };
        let ordered_key = key.is_integral() && !wide_int(key)
            || key.is_bool()
            || key.is_char()
            || key.ty_adt_def().is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String));
        ordered_key && fields.len() == 2 && fields[0] == key && fields[1] == value
            && !value.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
    }

    pub(super) fn ordered_map_insert_step(
        &mut self,
        key: Ty<'tcx>,
        value: Ty<'tcx>,
        acc: &str,
        item: &str,
        suffix: u32,
    ) -> Result<String, String> {
        let key_ty = self.ty(key)?;
        let value_ty = self.ty(value)?;
        let pair_ty = format!("({key_ty}, {value_ty})");
        let [k, v, at, old] = ["Key", "Value", "At", "Old"]
            .map(|part| self.unique_local(format!("baCollectMap{part}{suffix}")));
        let insert = format!(
            "match (try {acc}.insert({at}, ({k}, move {v}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
        );
        let duplicate = block(&[
            format!(
                "let {old}: {pair_ty} = match (try {acc}.remove({at})) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}"
            ),
            format!(
                "match (try {acc}.insert({at}, (move {old}.0, move {v}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
            ),
        ]);
        Ok(block(&[
            format!("let {k}: {key_ty} = move {item}.0"),
            format!("let {v}: {value_ty} = move {item}.1"),
            format!("let {at}: u64 = 0"),
            format!("while {at} < {acc}.len() && {acc}[{at}].0 < {k} {{ {at} += 1 }}"),
            format!(
                "if {at} < {acc}.len() && {acc}[{at}].0 == {k} {duplicate} else {{ {insert} }}"
            ),
        ]))
    }

    pub(super) fn direct_opaque_into_call(
        &self,
        recv: &'tcx Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let mut into_call = recv;
        loop {
            match into_call.kind {
                E::DropTemps(inner) | E::Use(inner, _) | E::AddrOf(_, _, inner) => {
                    into_call = inner;
                }
                _ => break,
            }
        }
        let E::MethodCall(_, source, [], _) = into_call.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(into_call.hir_id)?;
        let owner = self.tcx.trait_of_assoc(method)?;
        (self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
            && self.tcx.item_name(method).as_str() == "into_iter"
            && matches!(self.check.expr_ty_adjusted(source).kind(), ty::Param(_)))
        .then_some(into_call)
    }

    pub(super) fn direct_opaque_into_receiver(&self, recv: &'tcx Expr<'tcx>) -> bool {
        self.direct_opaque_into_call(recv).is_some()
    }

    // Poll a moved local in place only when nothing can reinitialize
    // the receiver between its move and the first poll.
    fn owned_local_fold(&self, call: &Expr<'tcx>) -> bool {
        let E::MethodCall(_, recv, [init, callback], _) = call.kind else { return false };
        let E::Closure(c) = callback.kind else { return false };
        let [state, _] = self.tcx.hir_body(c.body).params else { return false };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        // Moving a non-Copy cursor and each accumulator component
        // prevents aliases of the originals from observing loop writes.
        let owned = |part: &Expr<'tcx>| {
            self.expr_local(part).is_some()
                && self.check.expr_adjustments(part).is_empty()
                && matches!(self.check.expr_ty(part).kind(), ty::Param(_) | ty::Alias(..))
                && !self.tcx.type_is_copy_modulo_regions(env, self.check.expr_ty(part))
        };
        let movable = match (state.pat.kind, init.kind) {
            (PatKind::Tuple(bindings, dots), E::Tup(parts)) => {
                parts.len() >= 2
                    && dots.as_opt_usize().is_none()
                    && bindings.len() == parts.len()
                    && bindings.iter().all(|part|
                        matches!(part.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)))
                    && parts.iter().all(owned)
            }
            (PatKind::Binding(hir::BindingMode::NONE, _, _, None), E::Path(_)) => owned(init),
            _ => false,
        };
        movable
            && self.check.expr_adjustments(init).is_empty()
            && self.expr_local(recv).is_some()
            && matches!(self.check.expr_ty(recv).kind(), ty::Param(_))
            && !self.tcx.type_is_copy_modulo_regions(env, self.check.expr_ty(recv))
            && self.check.expr_adjustments(recv).is_empty()
            && self.iterator_method(call, "fold")
            && self.tcx.closure_captures(c.def_id).iter().all(|capture| capture.is_by_ref())
    }

    pub(super) fn owned_fold_field(&self, call: &Expr<'tcx>) -> bool {
        let E::MethodCall(_, recv, [init, callback], _) = call.kind else {
            return false;
        };
        if self.owned_local_fold(call) {
            return true;
        }
        if !matches!(callback.kind, E::Closure(_))
            || !(self.fixed_local(init) || matches!(init.kind, E::Lit(_)))
        {
            return false;
        }
        self.owned_iterator_field(recv) && self.fold_terminal(call)
            || self.enumerated_fold(call, recv).is_some()
    }

    // The adapter is already constructed. Its fold delegates to the
    // underlying fold starting at the current count, even after a partial read.
    fn enumerated_fold(&self, call: &Expr<'tcx>, recv: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        if !self.fold_terminal(call) || !self.moved_field(recv) {
            return None;
        }
        self.enumerated_inner(self.check.expr_ty(recv))
    }

    fn fold_terminal(&self, call: &Expr<'tcx>) -> bool {
        let Some(method) = self.check.type_dependent_def_id(call.hir_id) else {
            return false;
        };
        let Some(owner) = self.tcx.trait_of_assoc(method) else {
            return false;
        };
        match self.tcx.item_name(method).as_str() {
            "fold" if self.tcx.is_lang_item(owner, crate::LangItem::Iterator) => {}
            "rfold" if Some(owner) == self.double_ended_trait() => {}
            _ => return false,
        }
        true
    }

    pub(super) fn owned_iterator_field(&self, recv: &Expr<'tcx>) -> bool {
        matches!(self.check.expr_ty(recv).kind(), ty::Param(_)) && self.moved_field(recv)
    }

    fn moved_field(&self, recv: &Expr<'tcx>) -> bool {
        let E::Field(base, _) = recv.kind else {
            return false;
        };
        let ty = self.check.expr_ty(recv);
        self.fixed_local(base)
            && self.check.expr_ty(base).ty_adt_def().is_some_and(|def| def.is_struct())
            && self.check.expr_ty(base) == self.check.expr_ty_adjusted(base)
            && self.check.expr_ty_adjusted(recv) == ty
            && !self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                ty,
            )
    }

    // For an owned generic FnMut, reuse its mutable slot. Both arguments
    // are owned locals, consumed on this iteration only.
    fn fold_witness(
        &mut self,
        callback: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        output: Ty<'tcx>,
        acc: &str,
        value: &str,
    ) -> Code {
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let expected = [self.check.expr_ty(init), output];
        let (name, reference) = tcx.param_env(self.id).caller_bounds().find_map(|clause| {
            let bound = tcx.instantiate_bound_regions_with_erased(clause.as_trait_clause()?).trait_ref;
            if bound.self_ty() != self.check.expr_ty(callback) {
                return None;
            }
            let (name, ty::ClosureKind::FnMut, inputs) =
                crate::program::field_callback::witness(tcx, bound)? else { return None; };
            let normalized = tcx.try_normalize_erasing_regions(env, ty::Unnormalized::new_wip(inputs)).ok()?;
            (normalized.as_slice() == expected).then_some((name, bound))
        }).ok_or("mapped fold callback")?;
        self.propagated_refs.borrow_mut().push(reference);
        let slot = self.direct_value(callback)?;
        Ok(format!("{name}.invoke(mut {slot}, move {acc}, move {value})"))
    }

    // A limited Rev<&mut Fuse<I>> delegates to try_rfold, stopping
    // without another poll as soon as the requested count is reached.
    fn reverse_fuse_limit(
        &self,
        take: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, rev, [limit], _) = take.kind else { return None };
        let E::MethodCall(_, borrow, [], _) = rev.kind else { return None };
        let E::MethodCall(_, source, [], _) = borrow.kind else { return None };
        let cursor = self.check.expr_ty(source);
        if !crate::types::is_std_iter_fuse(self.tcx, cursor)
            || self.expr_local(source).is_none()
            || !self.iterator_method(borrow, "by_ref")
            || !self.iterator_method(rev, "rev")
            || !self.iterator_method(take, "take")
            || !matches!(self.check.expr_ty(borrow).kind(),
                ty::Ref(_, target, hir::Mutability::Mut) if *target == cursor)
            || self.check.expr_ty_adjusted(source) != self.check.expr_ty(borrow)
            || self.check.expr_ty_adjusted(borrow) != self.check.expr_ty(borrow)
            || [rev, take, limit].iter().any(|part|
                !self.check.expr_adjustments(part).is_empty())
            || !self.check.expr_ty(limit).is_usize()
        {
            return None;
        }
        Some((source, limit))
    }

    // Fuse::fold consumes the optional cursor, skipping the reduction when
    // it is absent. Poll only a proven default fold on the inner iterator.
    fn fused_fold(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        // A unary variant constructor is a pure map. Its resolved type
        // supplies the payload and the complete enum instantiation.
        let (receiver, mapper) = if let E::MethodCall(_, source, [mapper], _) = receiver.kind
            && self.iterator_method(receiver, "map")
            && (crate::types::is_std_iter_fuse(self.tcx, self.check.expr_ty(source))
                || self.reverse_fuse_limit(source).is_some())
            && self.check.expr_adjustments(receiver).is_empty()
            && matches!(mapper.kind, E::Path(_))
            && self.check.expr_adjustments(mapper).is_empty()
            && let ty::FnDef(id, args) = *self.check.expr_ty(mapper).kind()
            && id.is_local()
            && matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..))
            && self.tcx.def_kind(self.tcx.parent(id)) == hir::def::DefKind::Variant
        {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let sig = self.tcx.fn_sig(id).instantiate(self.tcx, args.skip_binder())
                .skip_normalization().skip_binder();
            if sig.inputs().len() != 1
                || recv_item(self.tcx, env, self.check.expr_ty(source)) != Some(sig.inputs()[0])
                || self.program.types.borrowed(sig.output())
            {
                return Ok(None);
            }
            (source, Some((id, sig.output())))
        } else {
            (receiver, None)
        };
        let partial = self.reverse_fuse_limit(receiver);
        let reverse = !self.iterator_method(call, "fold");
        if !self.fold_terminal(call) || (reverse && partial.is_some()) {
            return Ok(None);
        }
        let receiver = partial.map_or(receiver, |(source, _)| source);
        let callback = match callback.kind {
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, slot)
                if partial.is_some()
                    && self.expr_local(slot).is_some()
                    && self.check.expr_adjustments(callback).is_empty()
                    && matches!(self.check.expr_ty(callback).kind(),
                        ty::Ref(_, inner, hir::Mutability::Mut) if *inner == self.check.expr_ty(slot))
                => slot,
            _ => callback,
        };
        let receiver_ty = self.check.expr_ty(receiver);
        let peekable = crate::types::is_std_iter_peekable(self.tcx, receiver_ty);
        let skip = crate::types::std_iter_adaptor(self.tcx, receiver_ty) == Some("skip");
        let fused = if peekable || skip {
            let ty::Adt(_, args) = receiver_ty.kind() else { return Ok(None) };
            args.type_at(0)
        } else {
            receiver_ty
        };
        // A terminal fold may move a field of an owned mutable argument
        // after earlier mutations. The seed is a plain local (checked
        // below), and the closure must not capture any part of the owner.
        let terminal_field = if !reverse && !peekable && partial.is_none() && mapper.is_none()
            && let E::Field(base, _) = receiver.kind
            && let E::Closure(closure) = callback.kind
            && let Some(key) = self.expr_local(base)
            && self.is_body_tail(call)
        {
            let body = self.tcx.hir_body_owned_by(self.id.expect_local());
            body.params.first().is_some_and(|p| p.pat.hir_id == key)
                && self.program.functions[&self.key].owned.contains(&0)
                && self.check.expr_adjustments(base).is_empty()
                && self.check.expr_ty(base).ty_adt_def()
                    .is_some_and(|d| d.is_struct() && !d.has_dtor(self.tcx))
                && self.tcx.closure_captures(closure.def_id).iter().all(|cap| cap.is_by_ref())
                && !self.tcx.upvars_mentioned(closure.def_id).is_some_and(|vars| vars.contains_key(&key))
        } else {
            false
        };
        if !crate::types::is_std_iter_fuse(self.tcx, fused)
            || (reverse && (peekable || skip))
            || (skip && (self.expr_local(receiver).is_none() || !matches!(callback.kind, E::Closure(_))))
            || !(terminal_field || self.moved_field(receiver) || self.expr_local(receiver).is_some()
                || (peekable && matches!(receiver.kind, E::Field(base, _)
                    if self.expr_local(base).is_some()
                        && self.check.expr_adjustments(base).is_empty()
                        && self.check.expr_ty(base).ty_adt_def().is_some_and(|def| def.is_struct()))))
            || (partial.is_none() && !self.check.expr_adjustments(receiver).is_empty())
            || (self.expr_local(init).is_none() && !(skip && matches!(init.kind, E::Lit(_))))
            || self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                receiver_ty,
            )
            || !self.check.expr_adjustments(init).is_empty()
            || !(matches!(callback.kind, E::Closure(_))
                || (self.expr_local(callback).is_some()
                    && !self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        self.check.expr_ty(callback),
                    )
                    && self.check.expr_adjustments(callback).is_empty()
                    && matches!(self.check.expr_ty(callback).kind(), ty::Param(param)
                        if mapper.is_some() || self.program.functions[&self.key].callables.contains_key(&param.index))))
        {
            return Ok(None);
        }
        let ty::Adt(_, types) = fused.kind() else { return Ok(None) };
        let inner = types.type_at(0);
        let ty::Param(param) = inner.kind() else { return Ok(None) };
        let backwards = reverse || partial.is_some();
        let (owner, poll, reduction) = if backwards {
            (self.double_ended_trait().ok_or("DoubleEndedIterator")?, "next_back", "try_rfold")
        } else {
            (self.tcx.lang_items().iterator_trait().ok_or("iterator trait")?, "next", "try_fold")
        };
        let method = |name: &str| {
            self.tcx.associated_items(owner).in_definition_order()
                .find(|method| method.name().as_str() == name)
                .map(|method| method.def_id)
                .ok_or("iterator reduction method")
        };
        let next = method(poll)?;
        let try_fold = method(reduction)?;
        if skip {
            self.require_skip_defaults(inner)?;
        }
        if partial.is_some() {
            self.require_default_fuse(inner)?;
        } else {
            let fold = self.check.type_dependent_def_id(call.hir_id).ok_or("fold method")?;
            self.default_reductions.insert((fold, param.index));
        }
        self.default_reductions.insert((try_fold, param.index));
        self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [inner]));
        self.iterator_primitive(owner, next, poll);
        let name = crate::types::trait_name(self.tcx, owner);
        let source = self.direct_value(receiver)?;
        let cursor = self.unique_local("baFused".into());
        let acc = self.unique_local("baFoldAcc".into());
        let item = self.unique_local("baFoldItem".into());
        let seed = self.expr(init)?;
        let ty = self.ty(self.check.expr_ty(call))?;
        let mut setup = Vec::new();
        let mut steps = Vec::new();
        let remaining = if let Some((_, limit)) = partial {
            let count = self.unique_local("baRemaining".into());
            setup.push(format!("let {count}: u64 = {}", self.expr(limit)?));
            steps.push(format!("{count} -= 1"));
            Some(count)
        } else {
            None
        };
        setup.push(format!("let {acc}: {ty} = {seed}"));
        let value = if let Some((id, output)) = mapper {
            let mapped = self.unique_local("baMapped".into());
            let variant = self.tuple_constructor(id, output, &item)?;
            steps.push(format!("let {mapped} = {variant}"));
            mapped
        } else {
            item.clone()
        };
        let update = if let Some((_, output)) = mapper
            && let ty::Param(param) = self.check.expr_ty(callback).kind()
            && !self.program.functions[&self.key].callables.contains_key(&param.index)
        {
            self.fold_witness(callback, init, output, &acc, &value)?
        } else {
            self.iterator_callback(callback, &[&acc, &value], &mut setup)?
        };
        steps.push(format!("{acc} = {update}"));
        if let Some(remaining) = remaining {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let element = recv_item(self.tcx, env, inner).ok_or("Fuse item")?;
            let result = format!("Option<{}>", self.ty(element)?);
            let serial = call.hir_id.local_id.as_u32();
            let invoke = format!("{name}.{poll}(mut {{value}})");
            let next = self.fuse_poll(&source, &result, serial, &cursor, &invoke);
            setup.push(format!(
                "while {remaining} > 0 {{ match {next} {{ .Some({item}) => {}, .None => break }} }}",
                block(&steps)
            ));
            setup.push(acc);
            return Ok(Some(block(&setup)));
        }
        if skip {
            let pending = self.unique_local("baSkip".into());
            setup.push(format!("let {pending} = {source}.n"));
            steps.insert(0, format!("if {pending} > 0 {{ {pending} -= 1; continue }}"));
        }
        let next_call = format!("{name}.{poll}(mut {cursor})");
        let body = Self::opaque_loop(&next_call, &item, &steps);
        if peekable {
            // Peekable::fold handles a cached item before delegating to
            // Fuse::fold. A cached end short-circuits even the first poll.
            let more = self.unique_local("baContinue".into());
            setup.push(format!(
                "let {more} = match move {source}.peeked {{ .None => true, .Some(.None) => false, .Some(.Some({item})) => {{ {acc} = {update}; true }} }}"
            ));
            setup.push(format!(
                "if {more} {{ match move {source}.iter.iter {{ .None => {{}}, .Some({cursor}) => {{ {body} }} }} }}"
            ));
        } else {
            let fuse = if skip { format!("{source}.iter") } else { source };
            setup.push(format!("match move {fuse}.iter {{ .None => {{}}, .Some({cursor}) => {{ {body} }} }}"));
        }
        setup.push(acc);
        Ok(Some(block(&setup)))
    }

    // FromIterator may stop before the source is exhausted. Keep the
    // adapter and the destination together in the iterator's contract,
    // passing the real closure once instead of materializing a Vec.
    fn adapted_collect(
        &mut self,
        call: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::MethodCall(_, source, [adapter], _) = recv.kind else { return None };
        let E::Field(base, _) = source.kind else { return None };
        let (op, signature, mode, args) = if self.iterator_method(recv, "filter") {
            ("BaIteratorFilterCollect", "<A, C>", "", "(A) -> bool")
        } else if self.iterator_method(recv, "filter_map") {
            ("BaIteratorFilterMapCollect", "<A, B, C>", "move ", "(move A) -> Option<B>")
        } else if self.iterator_method(recv, "map") {
            ("BaIteratorMapCollect", "<A, B, C>", "move ", "(move A) -> B")
        } else {
            return None;
        };
        let E::Closure(closure) = adapter.kind else { return None };
        let [capture] = self.tcx.closure_captures(closure.def_id) else { return None };
        let key = capture.get_root_variable();
        let hir::Node::LetStmt(local) = self.tcx.parent_hir_node(key) else { return None };
        let E::Field(owner, _) = local.init?.kind else { return None };
        let iter = self.check.expr_ty(source);
        let target = self.check.expr_ty(call);
        if !self.key.is_original() || !self.is_body_tail(call)
            || !self.iterator_method(call, "collect") || !self.owned_iterator_field(source)
            || !matches!(target.kind(), ty::Param(_))
            || self.check.node_args(call.hir_id).type_at(0) != self.check.expr_ty(recv)
            || self.check.node_args(recv.hir_id).type_at(0) != iter
            || self.expr_local(base) != self.expr_local(owner)
            || !matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::MUT, id, _, None) if id == key)
            || !matches!(capture.place.base_ty.kind(), ty::Param(_))
            || !capture.place.projections.is_empty()
            || ![source, adapter, recv, local.init?].iter().all(|e| self.check.expr_adjustments(e).is_empty())
        {
            return None;
        }
        let item = self.tcx.get_diagnostic_item(sym::IteratorItem)?;
        let input = self.normalized_item(item, iter)?;
        let output = self.normalized_item(item, self.check.expr_ty(recv))?;
        let body = self.tcx.hir_body(closure.body);
        let [arg] = body.params else { return None };
        let actual = self.check.pat_ty(arg.pat);
        let predicate = self.iterator_method(recv, "filter");
        if !matches!(arg.pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            || self.program.types.borrowed(input) || self.program.types.borrowed(output)
            || !self.check.expr_adjustments(body.value).is_empty()
            || (predicate && !matches!(actual.kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == input))
            || (!predicate && actual != input)
        {
            return None;
        }
        let witness = if predicate {
            self.tcx.mk_args(&[iter.into(), input.into(), target.into()])
        } else {
            self.tcx.mk_args(&[iter.into(), input.into(), output.into(), target.into()])
        };
        Some((|| {
            let item = self.unique_local("baCollectItem".into());
            let mut setup = Vec::new();
            let mapped = self.iterator_callback(adapter, &[&item], &mut setup)?;
            let input = self.ty(input)?;
            let result = self.ty(self.check.expr_ty(body.value))?;
            let src = self.direct_value(source)?;
            self.method_witnesses.push((rustc_span::Symbol::intern(op), witness));
            self.program.types.witness_declarations.borrow_mut().insert(
                op.into(),
                format!("pub trait {op}{signature} {{\n    fn collect(move iter: Self, f: {args}) -> C\n}}"),
            );
            setup.push(format!(
                "{op}.collect(move {src}, {{ ({mode}{item}: {input}) -> {result} => {mapped} }})"
            ));
            Ok(block(&setup))
        })())
    }

    // Map, Filter and FilterMap forward fold and rfold to the inner iterator.
    // A poll loop is equivalent only when both the adapter constructor and
    // the inner reduction are defaults. The closure borrows its captures
    // and the final callback and seed are stable local values.
    fn adapted_field_fold(
        &mut self,
        call: &Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, source, [adapter], _) = recv.kind else {
            return Ok(None);
        };
        let [init, callback] = args else { return Ok(None) };
        let E::Closure(closure) = adapter.kind else { return Ok(None) };
        let map = self.iterator_method(recv, "map");
        let filter_map = self.iterator_method(recv, "filter_map");
        if !(map || filter_map || self.iterator_method(recv, "filter"))
            || !self.fold_terminal(call)
            || !self.owned_iterator_field(source)
            || !self.fixed_local(init)
            || !self.fixed_local(callback)
            || !self.check.expr_adjustments(init).is_empty()
            || !self.check.expr_adjustments(callback).is_empty()
            || !matches!(self.check.expr_ty(callback).kind(), ty::Param(param)
                if self.program.functions[&self.key].callables.contains_key(&param.index))
            || self.tcx.closure_captures(closure.def_id).iter().any(|capture| !capture.is_by_ref())
        {
            return Ok(None);
        }
        let ty::Param(param) = self.check.expr_ty(source).kind() else { return Ok(None) };
        let constructor = self.check.type_dependent_def_id(recv.hir_id).ok_or("iterator adapter")?;
        let terminal = self.check.type_dependent_def_id(call.hir_id).ok_or("adapter terminal")?;
        let Some(next) = self.direct_opaque_iterator_pipeline(terminal, source, setup)? else {
            return Ok(None);
        };
        let owner = self.tcx.trait_of_assoc(terminal).ok_or("adapter reduction trait")?;
        self.propagated_refs.borrow_mut().push(ty::TraitRef::new(
            self.tcx, owner, [self.check.expr_ty(source)],
        ));
        self.default_reductions.insert((constructor, param.index));
        let result = self.iterator_callback(adapter, &[item], setup)?;
        if map || filter_map {
            let output = self.check.expr_ty(self.tcx.hir_body(closure.body).value);
            if self.program.types.borrowed(output) {
                return Err("borrowed map output".into());
            }
            let ty = self.ty(output)?;
            let mapped = self.unique_local("baMapped".into());
            steps.push(format!("let {mapped}: {ty} = {result}"));
            if map {
                *item = mapped;
                return Ok(Some(next));
            }
            let kept = self.unique_local("baKept".into());
            let value = self.unique_local("baValue".into());
            steps.push(format!(
                "let {kept} = match move {mapped} {{ .Some({value}) => {value}, .None => continue }}"
            ));
            *item = kept;
        } else {
            steps.push(format!("if !({result}) {{ continue }}"));
        }
        Ok(Some(next))
    }

    pub(super) fn iterator_cursor_place(&self, terminal: DefId, recv: &Expr<'tcx>) -> bool {
        // Polling next reuses the same place on every iteration. A field
        // on a local struct is stable, unlike an indexed or computed base.
        match recv.kind {
            E::Path(_) => true,
            E::Field(base, _) => {
                matches!(self.tcx.item_name(terminal).as_str(), "find" | "find_map" | "rfind" | "try_fold" | "try_rfold")
                    && self.expr_local(base).is_some()
                    && self.check.expr_ty(base).peel_refs() == self.check.expr_ty_adjusted(base).peel_refs()
                    && self.check.expr_ty(base).peel_refs().ty_adt_def().is_some_and(|def| def.is_struct())
            }
            _ => false,
        }
    }

    // A direct `into_iter` on a generic IntoIterator input has no Blood
    // collection representation. Materialize only the opaque iterator state;
    // terminals then poll `next` in a while loop with their usual per-item
    // logic, preserving the same consumption order as Rust.
    pub(super) fn direct_opaque_iterator_pipeline(
        &mut self,
        terminal: DefId,
        recv: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        // Only reduce a default terminal and its default short-circuit
        // reduction. A reverse cursor must never enter a forward pipeline.
        let reborrow = crate::types::reversed_reborrow(self.tcx, &self.check, terminal, recv);
        let reverse = reborrow.is_some()
            || matches!(self.tcx.item_name(terminal).as_str(), "rfind" | "rfold" | "try_rfold");
        let recv = reborrow.map_or(recv, |(base, _, _)| base);
        let receiver_ty = self.check.expr_ty_adjusted(recv);
        if reborrow.is_some() && self.program.types.enumerate_inner(receiver_ty.peel_refs()).is_some() {
            return Ok(None);
        }
        let cursor = match *receiver_ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Mut) if self.iterator_cursor_place(terminal, recv) => Some(inner),
            ty::Param(_) if matches!(self.tcx.item_name(terminal).as_str(), "fold" | "rfold") => {
                Some(receiver_ty)
            }
            _ => None,
        };
        if let Some(inner) = cursor
            && (matches!(inner.kind(), ty::Param(_)) || !inner.has_non_region_param())
        {
            let (iterator, required) = match reborrow {
                Some((_, owner, by_ref)) => (owner, by_ref),
                None => (self.tcx.trait_of_assoc(terminal).ok_or("iterator trait")?, terminal),
            };
            let method = |name: &str| {
                self.tcx.associated_items(iterator).in_definition_order()
                    .find(|item| item.name().as_str() == name)
                    .map(|item| item.def_id)
                    .ok_or("iterator method")
            };
            let next = method(if reverse { "next_back" } else { "next" })?;
            let reduction = method(if reverse { "try_rfold" } else { "try_fold" })?;
            if let ty::Param(param) = inner.kind() {
                self.default_reductions.insert((reduction, param.index));
                self.default_reductions.insert((required, param.index));
            } else {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if traits::iterator_method_overridden(self.tcx, env, reduction, inner) {
                    return Err(format!("iterator {} witness", self.tcx.item_name(reduction)));
                }
                // Specializations can poll a local next directly. An unrelated
                // projected method may make the full generic impl unavailable.
                if inner.ty_adt_def().is_some_and(|def| def.did().is_local()) {
                    let site = self.tcx.mk_args(&[inner.into()]);
                    let (target, actual) = self.resolved(next, site);
                    if target.is_local() {
                        let key = self.call_key(target, actual)?;
                        return self.invoke_instantiated(key, &[recv], None, Some(actual), None, None)
                            .map(Some);
                    }
                }
            }
            let site = self.tcx.mk_args(&[receiver_ty.into()]);
            return self.call_operation_with_site(recv, iterator, next, &[recv], false, Some(site))
                .map(Some);
        }
        if reverse {
            return Ok(None);
        }
        let Some(into_call) = self.direct_opaque_into_call(recv) else {
            return Ok(None);
        };
        let E::MethodCall(_, source, [], _) = into_call.kind else {
            return Ok(None);
        };
        let source_ty = self.check.expr_ty_adjusted(source);
        let iterator_ty = self.check.expr_ty(into_call);
        if !matches!(source_ty.kind(), ty::Param(_)) {
            return Ok(None);
        }
        let initial = self.expr(into_call)?;
        self.opaque_iterator_state(source_ty, iterator_ty, initial, into_call.hir_id, setup)
    }

    pub(super) fn enumerated_cursor(&self, recv: &Expr<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Ref(_, cursor, hir::Mutability::Mut) = self.check.expr_ty_adjusted(recv).kind() else {
            return None;
        };
        if self.check.expr_ty(recv).peel_refs() != *cursor {
            return None;
        }
        self.enumerated_inner(*cursor)
    }

    fn enumerated_inner(&self, cursor: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let inner = self.program.types.enumerate_inner(cursor)?;
        let local = inner.ty_adt_def().is_some_and(|def| def.did().is_local());
        (matches!(inner.kind(), ty::Param(_)) || (local && !inner.has_non_region_param()))
            .then_some(inner)
    }

    // Enumerate delegates both reductions to its inner iterator. A borrowed
    // cursor retains the increment even on the item that stops find_map.
    fn poll_enumerated_cursor(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        inner: Ty<'tcx>,
        terminal: DefId,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let owner = self.tcx.lang_items().iterator_trait().ok_or("iterator trait")?;
        let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("next method")?;
        let fold = self.tcx.item_name(terminal).as_str() == "fold";
        if let ty::Param(param) = inner.kind() {
            self.default_reductions.insert((owner, param.index));
            if fold {
                self.default_reductions.insert((terminal, param.index));
            }
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [inner]));
        } else {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if traits::iterator_try_fold_overridden(self.tcx, env, owner, inner) {
                return Err("iterator try_fold witness".into());
            }
            if fold && traits::iterator_method_overridden(self.tcx, env, terminal, inner) {
                return Err("iterator fold witness".into());
            }
            self.concrete_witnesses.push((owner, inner));
        }
        let witness = self.iterator_next_witness(owner, next);
        let place = self.expr(recv)?;
        let pair = self.unique_local("baEnumerated".into());
        steps.push(format!("let {pair} = ({place}.count, {item})"));
        steps.push(format!("{place}.count += 1"));
        *item = pair;
        Ok(Some(format!("{witness}.next(mut {place}.iter)")))
    }

    fn reverse_enumerated_cursor(
        &self,
        terminal: DefId,
        recv: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, DefId, Ty<'tcx>)> {
        let (base, owner, _) =
            crate::types::reversed_reborrow(self.tcx, &self.check, terminal, recv)?;
        if !self.iterator_cursor_place(terminal, base) {
            return None;
        }
        Some((base, owner, self.enumerated_cursor(base)?))
    }

    // Enumerate reads len once before either reverse reduction. Backward
    // consumption leaves count untouched, including on short-circuit.
    fn poll_reverse_enumerated_cursor(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        inner: Ty<'tcx>,
        owner: DefId,
        terminal: DefId,
        before_poll: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let exact = crate::types::exact_size_iterator(tcx).ok_or("ExactSizeIterator")?;
        let method = |tr: DefId, name: &str| {
            tcx.associated_items(tr).in_definition_order()
                .find(|item| item.name().as_str() == name)
                .map(|item| item.def_id)
                .ok_or("reverse iterator method")
        };
        let try_rfold = method(owner, "try_rfold")?;
        let consuming = tcx.item_name(terminal).as_str() == "rfold";
        if let ty::Param(param) = inner.kind() {
            self.default_reductions.insert((try_rfold, param.index));
            if consuming {
                self.default_reductions.insert((terminal, param.index));
            }
            for tr in [owner, exact] {
                self.propagated_refs.borrow_mut().push(ty::TraitRef::new(tcx, tr, [inner]));
            }
        } else {
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            if traits::iterator_method_overridden(tcx, env, try_rfold, inner)
                || consuming && traits::iterator_method_overridden(tcx, env, terminal, inner)
            {
                return Err("reverse iterator reduction witness".into());
            }
            self.concrete_witnesses.extend([(owner, inner), (exact, inner)]);
        }
        self.iterator_primitive(owner, method(owner, "next_back")?, "next_back");
        self.iterator_primitive(exact, method(exact, "len")?, "len");
        let place = self.expr(recv)?;
        let total = self.unique_local("baEnumerateTotal".into());
        let pair = self.unique_local("baEnumerated".into());
        let size = crate::types::trait_name(tcx, exact);
        let witness = crate::types::trait_name(tcx, owner);
        before_poll.push(format!("let {total}: u64 = {place}.count + {size}.len({place}.iter)"));
        steps.push(format!("{total} -= 1"));
        steps.push(format!("let {pair} = ({total}, {item})"));
        *item = pair;
        Ok(Some(format!("{witness}.next_back(mut {place}.iter)")))
    }

    // Enumerate::fold forwards to the underlying fold. The equivalent
    // next loop needs both methods on the owned cursor to be defaults.
    fn opaque_enumerate_pipeline(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, base, [], _) = recv.kind else { return Ok(None) };
        let ty = self.check.expr_ty(base);
        let ty::Param(param) = ty.kind() else { return Ok(None) };
        if !self.iterator_method(recv, "enumerate") || !matches!(base.kind, E::Path(_))
            || self.check.expr_ty_adjusted(base) != ty
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        let owner = tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        let enumerate = self.check.type_dependent_def_id(recv.hir_id).ok_or("enumerate")?;
        let fold = tcx.associated_items(owner).in_definition_order()
            .find(|method| method.name().as_str() == "fold")
            .ok_or("Iterator::fold")?;
        self.default_reductions.insert((enumerate, param.index));
        self.default_reductions.insert((fold.def_id, param.index));
        let next = tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("Iterator::next")?;
        let reference = Ty::new_mut_ref(tcx, tcx.lifetimes.re_erased, ty);
        let site = tcx.mk_args(&[reference.into()]);
        let call = self.call_operation_with_site(base, owner, next, &[base], false, Some(site))?;
        let count = self.unique_local("baEnumerate".into());
        let pair = self.unique_local("baEnumerated".into());
        setup.push(format!("let {count}: u64 = 0"));
        steps.push(format!("let {pair} = ({count}, {item})"));
        steps.push(format!("{count} += 1"));
        *item = pair;
        Ok(Some(call))
    }

    // A concrete local iterator can be consumed statefully when its own
    // reduction is the default next-driven one. Materialize the base state
    // once, poll the statically selected next implementation, and compose
    // standard map closures in pull order. Captureless closures keep the
    // omitted adapter object free of capture-order and observable drop effects.
    fn concrete_machine_pipeline(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let mut base = recv;
        let mut mappers = Vec::new();
        while let E::MethodCall(_, inner, [mapper], _) = base.kind
            && self.iterator_method(base, "map")
        {
            if !self.check.expr_adjustments(inner).is_empty() {
                return Ok(None);
            }
            mappers.push(mapper);
            base = inner;
        }
        if mappers.is_empty() {
            return Ok(None);
        }
        let iterator_ty = self.check.expr_ty(base);
        let outer_iterator_ty = self.check.expr_ty(recv);
        if matches!(iterator_ty.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..) | ty::Param(_))
            || self.type_contains_drop(iterator_ty)
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let owner = self.tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        let fold = self.tcx.associated_items(owner).in_definition_order()
            .find(|method| method.name().as_str() == "fold")
            .map(|method| method.def_id)
            .ok_or("Iterator::fold")?;
        let terminal = self.check.type_dependent_def_id(e.hir_id).ok_or("iterator terminal")?;
        // Integer Sum/Product in core are exactly the next-order fold this
        // machine emits. A user implementation of those traits may use a
        // different accumulation algorithm, so do not infer it from next.
        if matches!(self.tcx.item_name(terminal).as_str(), "sum" | "product")
            && !matches!(self.check.expr_ty(e).kind(), ty::Int(_) | ty::Uint(_))
        {
            return Ok(None);
        }
        if super::traits::iterator_method_overridden(self.tcx, env, terminal, outer_iterator_ty)
            || super::traits::iterator_method_overridden(self.tcx, env, fold, iterator_ty)
            || super::traits::iterator_try_fold_overridden(self.tcx, env, owner, iterator_ty)
        {
            return Ok(None);
        }
        for mapper in &mappers {
            if let E::Closure(closure) = mapper.kind {
                // A capture is read once when Rust constructs the closure,
                // while this machine lowers the closure body at every pull.
                // Even a Copy capture could observe an intervening rebound
                // binding, so only captureless closures preserve the order.
                if !self.tcx.closure_captures(closure.def_id).is_empty() {
                    return Ok(None);
                }
            } else if !matches!(self.check.expr_ty(mapper).kind(), ty::FnDef(..)) {
                return Ok(None);
            }
        }
        let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("Iterator::next")?;
        let site = self.tcx.mk_args(&[iterator_ty.into()]);
        let (target, types) = self.resolved(next, site);
        if target == next || !target.is_local() {
            return Ok(None);
        }
        let key = self.call_key(target, types)?;
        if self.program.functions.get(&key).is_none_or(|f| f.todo.is_some()) {
            return Ok(None);
        }

        let suffix = base.hir_id.local_id.as_u32();
        let state = self.unique_local(format!("baMachineState{suffix}"));
        let initial = self.expr(base)?;
        let state_ty = self.ty(iterator_ty)?;
        setup.push(format!("let {state}: {state_ty} = {initial}"));
        self.temporary_loan_roots.insert(base.hir_id, state.clone());
        let next_call = self.invoke_instantiated(key, &[base], None, Some(types), None, None);
        self.temporary_loan_roots.remove(&base.hir_id);
        let next_call = next_call?;

        for mapper in mappers.into_iter().rev() {
            let input = item.clone();
            let mapped = self.iterator_callback(mapper, &[&input], setup)?;
            let mapped_name = self.unique_local(format!("baConcreteMapped{suffix}"));
            steps.push(format!("let {mapped_name} = {mapped}"));
            *item = mapped_name;
        }
        Ok(Some(next_call))
    }

    // Collect or extend a Vec of records that own projected cursors. Each
    // mapper runs once between outer polls and moves its result into the Vec.
    pub(super) fn nested_cursor_vec(
        &mut self,
        adapter: &'tcx Expr<'tcx>,
        destination: Option<&'tcx Expr<'tcx>>,
        output: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::MethodCall(_, source, [mapper], _) = adapter.kind else { return Ok(None) };
        let E::Closure(closure) = mapper.kind else { return Ok(None) };
        let ty::Adt(def, args) = output.kind() else { return Ok(None) };
        let filter = self.iterator_method(adapter, "filter_map");
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !tcx.is_diagnostic_item(sym::Vec, def.did())
            || !self.program.types.global_allocator(args)
            || !(filter || self.iterator_method(adapter, "map"))
            || !tcx.closure_captures(closure.def_id).is_empty()
            || self.expr_local(source).is_none()
            || !self.check.expr_adjustments(source).is_empty()
            || recv_item(tcx, env, self.check.expr_ty(adapter)) != Some(args.type_at(0))
            || !args.type_at(0).walk().filter_map(|arg| arg.as_type()).any(|part|
                self.program.functions[&self.key].nested_projections.contains_key(&part)
                    && crate::program::NestedProjection::from_type(part)
                        .is_some_and(|(path, _)| path.into_iter(tcx)))
        {
            return Ok(None);
        }
        let cursor = self.check.expr_ty(source);
        let owner = tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        let mut setup = Vec::new();
        let place = if let Some(receiver) = destination {
            self.exclusive_place(receiver, &mut setup)?.ok_or("extend receiver")?
        } else {
            let result = self.unique_local("baRecords".into());
            setup.push(format!("let {result}: {} = []", self.ty(output)?));
            result
        };
        let poll = match cursor.kind() {
            ty::Param(p) if self.program.functions[&self.key].traits.contains(&(owner, p.index)) => {
                let constructor = self.check.type_dependent_def_id(adapter.hir_id).ok_or("adapter")?;
                self.default_reductions.insert((constructor, p.index));
                for method in tcx.associated_items(owner).in_definition_order() {
                    if matches!(method.name().as_str(), "try_fold" | "fold" | "size_hint" | "find_map") {
                        self.default_reductions.insert((method.def_id, p.index));
                    }
                }
                let next = tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("next")?;
                let witness = self.iterator_next_witness(owner, next);
                let state = self.unique_local("baOuter".into());
                setup.push(format!("let {state} = move {}", self.expr(source)?));
                format!("{witness}.next(mut {state})")
            }
            ty::Alias(_, alias) if traits::projected_into_iter(tcx, cursor) => {
                let initial = self.expr(source)?;
                self.opaque_iterator_state(alias.args.type_at(0), cursor, initial, source.hir_id, &mut setup)?
                    .ok_or("opaque outer iterator")?
            }
            _ => return Ok(None),
        };
        let item = self.unique_local("baOuterItem".into());
        let mapped = self.iterator_callback(mapper, &[&item], &mut setup)?;
        let value = self.unique_local("baRecord".into());
        let step = if filter {
            format!("match move {mapped} {{ .Some({value}) => {place}.push(move {value}), .None => {{}} }}")
        } else {
            format!("{place}.push(move {mapped})")
        };
        setup.push(Self::opaque_loop(&poll, &item, &[step]));
        setup.push(if destination.is_some() { "()".into() } else { place });
        Ok(Some(block(&setup)))
    }

    // A lazy `map` over a generic IntoIterator projection cannot be
    // represented as a Blood collection. Lower the terminal loop directly:
    // conversion to the iterator state happens once, next mutates that state
    // before the mapper runs, and the mapper still runs once per yielded item.
    pub(super) fn opaque_map_pipeline(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
        steps: &mut Vec<String>,
        item: &mut String,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, into_expr, [mapper], _) = recv.kind else {
            return Ok(None);
        };
        if !self.iterator_method(recv, "map") {
            return Ok(None);
        }
        let next_call = if let E::MethodCall(_, range, [tail], _) = into_expr.kind
            && self.iterator_method(into_expr, "chain")
            && self.program.types.integer_range(self.check.expr_ty(range))
            && let E::Call(fun, [arg]) = tail.kind
            && matches!(fun.kind, E::Path(_))
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && crate::types::iter_export(self.tcx, "once") == Some(id)
            && self.check.expr_ty(arg).is_usize()
            && self.check.expr_adjustments(arg).is_empty()
            && self.check.expr_adjustments(range).is_empty()
            && self.check.expr_adjustments(tail).is_empty()
            && let Some((start, end, false)) = self.range_bounds(range, setup)?
        {
            // The singleton is evaluated before the mapper and polled once
            // after the range, even if the bounds were reversed. Never form
            // a length or an end + 1 that could overflow.
            let last = self.unique_local("baChainLast".into());
            let current = self.unique_local("baChainCurrent".into());
            let pending = self.unique_local("baChainPending".into());
            setup.push(format!("let {last}: u64 = {}", self.expr(arg)?));
            setup.push(format!("let {pending} = true"));
            format!("if {start} < {end} {{ let {current} = {start}; {start} += 1; Option<u64>.Some({current}) }} else if {pending} {{ {pending} = false; Option<u64>.Some({last}) }} else {{ Option<u64>.None }}")
        } else {
            let E::MethodCall(_, source, [], _) = into_expr.kind else {
                return Ok(None);
            };
            let Some(into_method) = self.check.type_dependent_def_id(into_expr.hir_id) else {
                return Ok(None);
            };
            let Some(into_trait) = self.tcx.trait_of_assoc(into_method) else {
                return Ok(None);
            };
            if !self.tcx.is_diagnostic_item(sym::IntoIterator, into_trait)
                || self.tcx.item_name(into_method).as_str() != "into_iter"
            {
                return Ok(None);
            }
            let source_ty = self.check.expr_ty_adjusted(source);
            let iterator_ty = self.check.expr_ty(into_expr);
            if !matches!(source_ty.kind(), ty::Param(_)) {
                return Ok(None);
            }
            let initial = self.expr(into_expr)?;
            let Some(next_call) = self.opaque_iterator_state(
                source_ty, iterator_ty, initial, into_expr.hir_id, setup,
            )? else {
                return Ok(None);
            };
            next_call
        };
        let suffix = into_expr.hir_id.local_id.as_u32();
        let input = item.clone();
        let mapped = if let E::Path(_) = mapper.kind
            && let ty::FnDef(fun, params) = *self.check.expr_ty(mapper).kind()
            && self.is_option_unwrap(fun)
        {
            self.unwrap_option(params.skip_binder().type_at(0), &input)?
        } else {
            self.iterator_callback(mapper, &[&input], setup)?
        };
        let mapped_name = self.unique_local(format!("baMapped{suffix}"));
        steps.push(format!("let {mapped_name} = {mapped}"));
        *item = mapped_name;
        Ok(Some(next_call))
    }

    pub(super) fn opaque_loop(next: &str, binder: &str, steps: &[String]) -> String {
        let iteration = format!(
            "match {next} {{ .Some({binder}) => {}, .None => break }}",
            block(steps)
        );
        format!("while true {}", block(&[iteration]))
    }

    // These adapters can discard a value, but never replace it with a
    // borrow from the source. The surviving payload can move into collect.
    fn filter_map_output(&self, mut recv: &Expr<'tcx>) -> bool {
        while let E::MethodCall(segment, inner, _, _) = recv.kind {
            let name = segment.ident.name;
            if !self.iterator_method(recv, name.as_str()) {
                return false;
            }
            match name.as_str() {
                "filter_map" => return true,
                "take" | "skip" | "filter" | "take_while" | "skip_while" => recv = inner,
                _ => return false,
            }
        }
        false
    }

    pub(super) fn iterator_method(&self, expr: &Expr<'tcx>, name: &str) -> bool {
        self.check
            .type_dependent_def_id(expr.hir_id)
            .is_some_and(|id| {
                self.tcx
                    .trait_of_assoc(id)
                    .is_some_and(|owner| self.tcx.is_lang_item(owner, crate::LangItem::Iterator))
                    && self.tcx.item_name(id).as_str() == name
            })
    }

    pub(crate) fn iterator_next_witness(&mut self, owner: DefId, next: DefId) -> String {
        self.operations.push(Operation {
            owner,
            method: next,
            name: "next".into(),
            declaration: "fn next(mut arg0: Self) -> Option<Self_Item>".into(),
            result: "Option<Self_Item>".into(),
            arg_count: 1,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            nested_witness: None,
            witness: None,
            byte_buffer_args: Vec::new(),
        });
        crate::types::trait_name(self.tcx, owner)
    }

    // find borrows an existing cursor. Poll that place directly before
    // testing each item, so an early match leaves the precise suffix.
    fn slice_cursor_find(
        &mut self,
        call: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(element) = self.program.types.slice_iter_element(self.check.expr_ty(recv)) else {
            return Ok(None);
        };
        if self.expr_local(recv).is_none()
            || !self.iterator_method(call, "find")
            || !matches!(predicate.kind, E::Closure(_))
            || !self.program.types.is_copy(element)
            || !self.program.types.slice_snapshot_element(element)
        {
            return Ok(None);
        }
        let Some(next) = self.slice_terminal(call, recv, "next", &[])? else { return Ok(None) };
        let item = self.unique_local("baCandidate".into());
        let found = self.unique_local("baMatch".into());
        let ty = self.ty(self.check.expr_ty(call))?;
        let mut lines = vec![format!("let {found}: {ty} = .None")];
        let test = self.iterator_callback(predicate, &[&item], &mut lines)?;
        let hit = block(&[format!("{found} = .Some({item})"), "break".into()]);
        lines.push(Self::opaque_loop(&next, &item, &[format!("if {test} {hit}")]));
        lines.push(found);
        Ok(Some(block(&lines)))
    }

    // `enumerate` on a mutable reborrow of a generic iterator is guaranteed
    // to use the blanket `&mut I` implementation rather than an enumerate
    // override on I. Poll the reborrowed iterator in place and run the proven
    // Enumerate adapter inside the loop. The reduction operation is recorded
    // as a witness obligation: if a concrete implementor overrides try_fold,
    // specialization validation rejects it instead of silently using next.
    fn reborrowed_enumerate_find(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        predicate: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self.iterator_method(e, "find") {
            return Ok(None);
        }
        let E::MethodCall(_, base, [], _) = recv.kind else {
            return Ok(None);
        };
        if !self.iterator_method(recv, "enumerate") || !matches!(base.kind, E::Path(_)) {
            return Ok(None);
        }
        let ty = self.check.expr_ty(base);
        let ty::Ref(_, inner, hir::Mutability::Mut) = ty.kind() else {
            return Ok(None);
        };
        let ty::Param(param) = inner.kind() else {
            return Ok(None);
        };
        let iterator = self.tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        let Some(next) = self
            .tcx
            .associated_items(iterator)
            .in_definition_order()
            .find(|item| item.name().as_str() == "next")
            .map(|item| item.def_id)
        else {
            return Err("Iterator::next".into());
        };
        let site = self.tcx.mk_args(&[ty.into()]);
        let next = self.call_operation_with_site(
            base,
            iterator,
            next,
            &[base],
            false,
            Some(site),
        )?;
        let output_ty = self.check.expr_ty(e);
        let ty::Adt(_, output_args) = output_ty.kind() else {
            return Err("enumerate find output".into());
        };
        let pair_ty = output_args.type_at(0);
        let pair_blood = self.ty(pair_ty)?;
        let output_blood = self.ty(output_ty)?;
        let n = e.hir_id.local_id.as_u32();
        let count = self.unique_local(format!("baEnumerate{n}"));
        let pair = self.unique_local(format!("baEnumerated{n}"));
        let found = self.unique_local(format!("baFound{n}"));
        let binder = self.unique_local(format!("baItem{n}"));
        let mut captures = Vec::new();
        let test = self.iterator_callback(predicate, &[&pair], &mut captures)?;
        let hit = block(&[
            format!("{found} = .Some({pair})"),
            "break".into(),
        ]);
        let steps = vec![
            format!("let {pair}: {pair_blood} = ({count}, {binder})"),
            format!("{count} += 1"),
            format!("if {test} {hit}"),
        ];
        let mut lines = vec![
            format!("let {count}: u64 = 0"),
            format!("let {found}: {output_blood} = .None"),
        ];
        lines.extend(captures);
        lines.push(Self::opaque_loop(&next, &binder, &steps));
        lines.push(found);
        self.default_reductions.insert((iterator, param.index));
        Ok(Some(block(&lines)))
    }

    // Vec::extend consumes each owned item directly. For a bounded reborrow
    // of Fuse<I>, restore the advanced iterator before pushing and never poll
    // past the limit. The first None permanently exhausts the Fuse.
    pub(super) fn extend_from_fuse(
        &mut self,
        source: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        self.drain_limited_fuse(source, element, Some(receiver))
    }

    // Collecting an owned Option yields its payload without polling anything.
    fn collect_option(
        &mut self,
        source: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, base, [], _) = source.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(base);
        let ty::Adt(def, args) = ty.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            || args.type_at(0) != element
            || element.is_ref()
            || !self.check.expr_adjustments(base).is_empty()
            || !self.check.type_dependent_def_id(source.hir_id)
                .and_then(|id| self.tcx.trait_of_assoc(id))
                .is_some_and(|tr| self.tcx.is_diagnostic_item(rustc_span::sym::IntoIterator, tr))
        {
            return Ok(None);
        }
        let n = source.hir_id.local_id.as_u32();
        let option = self.unique_local(format!("baOption{n}"));
        let items = self.unique_local(format!("baItems{n}"));
        let item = self.unique_local(format!("baElement{n}"));
        let value = self.expr(base)?;
        let element = self.ty(element)?;
        Ok(Some(block(&[
            format!("let {option}: Option<{element}> = {value}"),
            format!("let {items}: Vec<{element}> = []"),
            format!("match move {option} {{ .None => {{}}, .Some({item}) => {{ {items}.push({item}) }} }}"),
            items,
        ])))
    }

    // Skip::next uses nth and Skip::fold can advance the inner cursor.
    // Repeated next calls are equivalent only for default dispatch. Vec
    // growth can also observe a custom size_hint while collecting.
    fn require_skip_defaults(&mut self, inner: Ty<'tcx>) -> Result<(), String> {
        let ty::Param(param) = inner.kind() else { return Err("unresolved Skip cursor".into()) };
        self.require_default_fuse(inner)?;
        let owner = self.tcx.lang_items().iterator_trait().ok_or("Iterator")?;
        for method in self.tcx.associated_items(owner).in_definition_order() {
            if matches!(method.name().as_str(), "fuse" | "nth" | "advance_by" | "try_fold" | "size_hint") {
                self.default_reductions.insert((method.def_id, param.index));
            }
        }
        Ok(())
    }

    fn drain_limited_fuse(
        &mut self,
        source: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
        receiver: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some(owner) = tcx.lang_items().iterator_trait() else {
            return Ok(None);
        };
        let E::MethodCall(_, borrowed, [limit], _) = source.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, base, [], _) = borrowed.kind else {
            return Ok(None);
        };
        if !self.iterator_method(source, "take") || !self.iterator_method(borrowed, "by_ref") {
            return Ok(None);
        }
        let ty = self.check.expr_ty(base).peel_refs();
        let skip = crate::types::std_iter_adaptor(tcx, ty) == Some("skip");
        let ty = if skip {
            let ty::Adt(_, types) = ty.kind() else { return Ok(None) };
            if receiver.is_some() || self.expr_local(base).is_none()
                || self.check.expr_ty(base) != ty
                || self.check.node_args(borrowed.hir_id).type_at(0) != ty
                || !matches!(self.check.node_args(source.hir_id).type_at(0).kind(),
                    ty::Ref(_, target, hir::Mutability::Mut) if *target == ty)
                || !self.check.expr_adjustments(source).is_empty()
            {
                return Ok(None);
            }
            types.type_at(0)
        } else {
            ty
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !crate::types::is_std_iter_fuse(tcx, ty)
            || recv_item(tcx, env, ty) != Some(element)
        {
            return Ok(None);
        }
        let ty::Adt(_, args) = ty.kind() else {
            return Ok(None);
        };
        let Some(next) = tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "next")
            .map(|item| item.def_id)
        else {
            return Ok(None);
        };
        if skip {
            let inner = args.type_at(0);
            if !matches!(inner.kind(), ty::Param(_)) || !self.trait_bound_proven(owner, inner) {
                return Ok(None);
            }
            self.require_skip_defaults(inner)?;
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(tcx, owner, [inner]));
        } else if self.bound_trait(next, args.type_at(0)).is_none() || args.type_at(0).is_ref() {
            return Ok(None);
        }
        // VecDeque can consult size_hint while growing. Its traversal must
        // also be equivalent to repeated next even for a bounded reborrow.
        if let Some(receiver) = receiver
            && let ty::Adt(def, _) = self.check.expr_ty(receiver).peel_refs().kind()
            && tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
        {
            let ty::Param(p) = args.type_at(0).kind() else { return Ok(None) };
            for method in tcx.associated_items(owner).in_definition_order() {
                if matches!(method.name().as_str(), "size_hint" | "try_fold") {
                    self.default_reductions.insert((method.def_id, p.index));
                }
            }
        }
        let mut setup = Vec::new();
        let n = source.hir_id.local_id.as_u32();
        let destination = if let Some(receiver) = receiver {
            self.exclusive_place(receiver, &mut setup)?.ok_or("extend receiver")?
        } else {
            let items = self.unique_local(format!("baItems{n}"));
            setup.push(format!("let {items}: Vec<{}> = []", self.ty(element)?));
            items
        };
        let place = self
            .exclusive_place(base, &mut setup)?
            .ok_or("borrowed Fuse place")?;
        let count = self.unique_local(format!("baLimit{n}"));
        let inner = self.unique_local(format!("baInner{n}"));
        let current = self.unique_local(format!("baCurrent{n}"));
        let item = self.unique_local(format!("baElement{n}"));
        let witness = self.iterator_next_witness(owner, next);
        setup.push(format!("let {count}: u64 = {}", self.expr(limit)?));
        let (place, skipped) = if skip {
            // A zero limit must leave the pending skip intact. Otherwise,
            // Skip::next takes the counter before asking the inner iterator.
            let pending = self.unique_local(format!("baSkip{n}"));
            setup.push(format!("let {pending} = {place}.n"));
            setup.push(format!("if {count} > 0 {{ {place}.n = 0 }}"));
            (format!("{place}.iter"), format!("if {pending} > 0 {{ {pending} -= 1; continue }}\n            "))
        } else {
            (place, String::new())
        };
        setup.push(format!(
            "while {count} > 0 {{
    let {current} = match move {place}.iter {{
        .None => {{ {place}.iter = .None; break }},
        .Some({inner}) => {inner}
    }}
    match move {witness}.next(mut {current}) {{
        .None => {{ {place}.iter = .None; break }},
        .Some({item}) => {{
            {place}.iter = .Some({current})
            {skipped}{count} -= 1
            {destination}.push({item})
        }}
    }}
}}"
        ));
        if receiver.is_none() {
            setup.push(destination);
        }
        Ok(Some(block(&setup)))
    }

    pub(super) fn stream_item(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Param(param) = ty.kind() else {
            return None;
        };
        self.program.functions[&self.key]
            .streams
            .get(&param.index)
            .copied()
    }

    // Collect the items of an iterator argument before the call.
    pub(super) fn stream_argument(
        &mut self,
        arg: &'tcx Expr<'tcx>,
        callee: DefId,
        index: usize,
        item: Ty<'tcx>,
    ) -> Code {
        if self.stream_item(self.check.expr_ty(arg)) == Some(item) {
            return self.expr(arg);
        }
        let mut callbacks = StreamScan {
            callbacks: false,
            exits: false,
        };
        callbacks.visit_expr(arg);
        // A callback may panic or have effects, so every item must be used.
        if callbacks.callbacks && !drains(self.tcx, callee, index) {
            return Err("lazy iterator argument".into());
        }
        let n = arg.hir_id.local_id.as_u32();
        let binder = self.unique_local(format!("baItem{n}"));
        let items = self.unique_local(format!("baItems{n}"));
        let mut value = binder.clone();
        let (mut setup, mut steps) = (Vec::new(), Vec::new());
        let (source, _) = self.pipeline(arg, false, &mut setup, &mut steps, &mut value)?;
        self.seal_positions(&source, &mut steps);
        if source.starts_with("mut ") {
            return Err("mutable iterator argument".into());
        }
        steps.push(format!("{items}.push(({value}).clone())"));
        setup.push(format!("let {items}: Vec<{}> = []", self.ty(item)?));
        setup.push(format!("for {binder} in {source} {}", block(&steps)));
        setup.push(items);
        Ok(block(&setup))
    }

    fn stride(&mut self, count: &'tcx Expr<'tcx>, setup: &mut Vec<String>) -> Code {
        let step = self.unique_local(format!("baStep{}", count.hir_id.local_id.as_u32()));
        // Rust rejects zero when constructing the adapter, even on empty inputs.
        setup.push(format!("let {step}: u64 = {}", self.expr(count)?));
        setup.push(format!("assert {step} > 0"));
        Ok(step)
    }

    // `Vec::into_iter().rfold` consumes an already materialized vector from
    // the back. Popping the owned vector is therefore exact, including for
    // generic element data: no lazy iterator state or shared element view is
    // involved. Restrict the callback to an already evaluated local/reborrow
    // so receiver, initial accumulator and callback keep Rust's order.
    fn owned_vec_rfold(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if name != "rfold" {
            return Ok(None);
        }
        let [init, callback] = args else {
            return Ok(None);
        };
        let E::MethodCall(_, vector, [], _) = recv.kind else {
            return Ok(None);
        };
        let Some(into_iter) = self.check.type_dependent_def_id(recv.hir_id) else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(into_iter, crate::LangItem::IntoIterIntoIter) {
            return Ok(None);
        }
        let vector_ty = self.check.expr_ty(vector);
        if vector_ty != self.check.expr_ty_adjusted(vector) {
            return Ok(None);
        }
        let ty::Adt(def, vec_args) = vector_ty.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, def.did()) {
            return Ok(None);
        }
        let element = vec_args.type_at(0);
        if self.program.types.borrowed(element) {
            return Ok(None);
        }
        let mut callback_root = callback;
        loop {
            match callback_root.kind {
                E::DropTemps(inner) | E::Use(inner, _) | E::AddrOf(_, _, inner) => {
                    callback_root = inner;
                }
                _ => break,
            }
        }
        if self.expr_local(callback_root).is_none() {
            return Ok(None);
        }

        let n = e.hir_id.local_id.as_u32();
        let input = self.unique_local(format!("baRFoldInput{n}"));
        let acc = self.unique_local(format!("baRFoldAcc{n}"));
        let item = self.unique_local(format!("baRFoldItem{n}"));
        let mut captures = Vec::new();
        let step = self.iterator_callback(callback, &[&acc, &item], &mut captures)?;
        let input_ty = self.ty(vector_ty)?;
        let acc_ty = self.ty(self.check.expr_ty(e))?;
        if self.check.expr_ty(init) != self.check.expr_ty(e) {
            return Ok(None);
        }
        let mut lines = vec![
            format!("let {input}: {input_ty} = {}", self.value(vector)?),
            format!("let {acc}: {acc_ty} = {}", self.expr(init)?),
        ];
        lines.extend(captures);
        lines.extend([
            format!("while {input}.len() > 0 {{"),
            format!("    let {item} = match (try {input}.pop()) {{ .Ok(baRFoldValue) => baRFoldValue, .Err(_) => {{ assert false }} }}"),
            format!("    {acc} = {step}"),
            "}".to_string(),
            acc,
        ]);
        Ok(Some(block(&lines)))
    }

    fn wide_product_step(&mut self, out: Ty<'tcx>, acc: &str, item: &str, n: u32) -> String {
        let helper = if out.is_signed() {
            "baWideMulI128"
        } else {
            "baWideMulU128"
        };
        self.helper(helper);
        let product = self.unique_local(format!("baWideProduct{n}"));
        let mut lines = vec![format!("let {product}: ((u64, u64), bool) = {helper}({acc}, {item})")];
        if self.tcx.sess.overflow_checks() {
            lines.push(format!("assert !{product}.1"));
        }
        lines.push(format!("{acc} = {product}.0"));
        block(&lines)
    }

    // Blood cannot iterate a range of limb pairs. Evaluate both endpoints once
    // and stop before incrementing the last value, even at the integer maximum.
    fn wide_inclusive_range_product(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if name != "product" || !args.is_empty() || !self.iterator_method(e, "product") {
            return Ok(None);
        }
        let out = self.check.expr_ty(e);
        if !wide_int(out) {
            return Ok(None);
        }
        let mut range = recv;
        loop {
            match range.kind {
                E::DropTemps(inner) | E::Use(inner, _) => range = inner,
                E::Block(block, _) if block.stmts.is_empty() && let Some(inner) = block.expr => {
                    range = inner;
                }
                _ => break,
            }
        }
        let E::Call(fun, [lo, hi]) = range.kind else {
            return Ok(None);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(id, crate::LangItem::RangeInclusiveNew)
            || self.check.expr_ty(lo) != out
            || self.check.expr_ty(hi) != out
        {
            return Ok(None);
        }

        let n = e.hir_id.local_id.as_u32();
        let start = self.unique_local(format!("baWideRangeStart{n}"));
        let end = self.unique_local(format!("baWideRangeEnd{n}"));
        let item = self.unique_local(format!("baWideRangeItem{n}"));
        let acc = self.unique_local(format!("baWideRangeAcc{n}"));
        let next_low = self.unique_local(format!("baWideRangeNextLow{n}"));
        let carry = self.unique_local(format!("baWideRangeCarry{n}"));
        let non_empty = Self::wide_compare_parts(&start, &end, "<=", out.is_signed());
        let step = self.wide_product_step(out, &acc, &item, n);
        Ok(Some(block(&[
            format!("let {start}: (u64, u64) = {}", self.wide_value(lo)?),
            format!("let {end}: (u64, u64) = {}", self.wide_value(hi)?),
            format!("let {acc}: (u64, u64) = (1u64, 0u64)"),
            format!("if {non_empty} {{"),
            format!("    let {item}: (u64, u64) = {start}"),
            "    while true {".to_string(),
            format!("        {step}"),
            format!("        if {item}.0 == {end}.0 && {item}.1 == {end}.1 {{ break }}"),
            format!("        let {next_low}: u64 = {item}.0.wrapping_add(1u64)"),
            format!("        let {carry}: u64 = if {next_low} == 0u64 {{ 1u64 }} else {{ 0u64 }}"),
            format!("        {item} = ({next_low}, {item}.1.wrapping_add({carry}))"),
            "    }".to_string(),
            "}".to_string(),
            acc,
        ])))
    }

    // Erase only the standard Box unsizing of a half-open integer range
    // or its standard reverse adapter. Keep both bounds even for an empty
    // range, and never allocate a collection proportional to its length.
    pub(super) fn boxed_range(&mut self, expr: &'tcx Expr<'tcx>, item: Ty<'tcx>) -> Code {
        let E::Call(fun, [arg]) = expr.kind else {
            return Err("boxed iterator construction".into());
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Err("boxed iterator constructor".into());
        };
        let tcx = self.tcx;
        if tcx.crate_name(id.krate).as_str() != "alloc"
            || tcx.item_name(id).as_str() != "new"
            || tcx.trait_of_assoc(id).is_some()
            || !tcx.impl_of_assoc(id)
                .is_some_and(|owner| tcx.type_of(owner).skip_binder().is_box())
        {
            return Err("boxed iterator constructor".into());
        }
        let (range, reverse) = match arg.kind {
            E::MethodCall(_, recv, [], _) if self.iterator_method(arg, "rev") => (recv, true),
            _ => (arg, false),
        };
        let ty = self.check.expr_ty(range);
        if !self.program.types.integer_range(ty)
            || !matches!(ty.kind(), ty::Adt(_, args) if args.type_at(0) == item)
        {
            return Err("unsupported boxed iterator source".into());
        }
        let mut setup = Vec::new();
        let Some((start, end, false)) = self.range_bounds(range, &mut setup)? else {
            return Err("boxed iterator bounds".into());
        };
        setup.push(format!("({start}, {end}, {reverse})"));
        Ok(block(&setup))
    }

    pub(super) fn range_bounds(
        &mut self,
        x: &'tcx Expr<'tcx>,
        setup: &mut Vec<String>,
    ) -> Result<Option<(String, String, bool)>, String> {
        let n = x.hir_id.local_id.as_u32();
        let start = self.unique_local(format!("baRange{n}_start"));
        let end = self.unique_local(format!("baRange{n}_end"));
        if let ty::Adt(def, _) = self.check.expr_ty(x).kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
            && let E::Struct(_, fields, hir::StructTailExpr::None) = x.kind
        {
            // Evaluate bounds in written order, even for Range { end, start }.
            for field in fields {
                let bound = match field.ident.name.as_str() {
                    "start" => &start,
                    "end" => &end,
                    _ => return Err("unknown range field".into()),
                };
                let ty = self.ty(self.check.expr_ty(field.expr))?;
                let value = self.expr(field.expr)?;
                setup.push(format!("let {bound}: {ty} = {value}"));
            }
            return Ok(Some((start, end, false)));
        }
        if let E::Call(fun, [lo, hi]) = x.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self
                .tcx
                .is_lang_item(id, crate::LangItem::RangeInclusiveNew)
        {
            let ty = self.ty(self.check.expr_ty(lo))?;
            let low = self.with_callee(fun, |lower| lower.expr(lo))?;
            setup.push(format!("let {start}: {ty} = {low}"));
            setup.push(format!("let {end}: {ty} = {}", self.expr(hi)?));
            return Ok(Some((start, end, true)));
        }
        // Methods taking &mut self, such as nth, would advance a stored range.
        let ty = self.check.expr_ty(x);
        let advances = matches!(
            self.check.expr_ty_adjusted(x).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        );
        if self.program.types.integer_range(ty) && !advances {
            let pair = self.unique_local(format!("baRange{n}"));
            setup.push(format!("let {pair}: {} = {}", self.ty(ty)?, self.expr(x)?));
            let ty::Adt(_, args) = ty.kind() else {
                unreachable!()
            };
            let bound = self.ty(args.type_at(0))?;
            setup.push(format!("let {start}: {bound} = {pair}.0"));
            setup.push(format!("let {end}: {bound} = {pair}.1"));
            return Ok(Some((start, end, false)));
        }
        Ok(None)
    }

    // Conservative scan for an expression that is pure and total on every
    // input: no mutation, no arithmetic that can overflow or trap, no
    // panicking forms and no calls except rustc-resolved scalar classifier
    // methods. The result cannot depend on how many times or in which order
    // the expression runs. This deliberately rejects benign arithmetic: it
    // is a one-sided gate.
    fn pure_total_expr(
        tcx: TyCtxt<'tcx>,
        check: &ty::TypeckResults<'tcx>,
        e: &Expr<'tcx>,
        depth: u32,
    ) -> bool {
        let scalar = |e: &Expr<'tcx>| {
            let ty = check.expr_ty(e).peel_refs();
            ty.is_bool() || ty.is_char() || ty.is_numeric() || ty.is_str()
        };
        if depth > 24 {
            return false;
        }
        let scan = |inner: &Expr<'tcx>| Self::pure_total_expr(tcx, check, inner, depth + 1);
        match e.kind {
            E::Lit(_) | E::Path(_) => true,
            E::MethodCall(segment, receiver, [], _) => {
                let classifies_char = matches!(
                    segment.ident.as_str(),
                    "is_alphabetic"
                        | "is_alphanumeric"
                        | "is_ascii"
                        | "is_ascii_alphabetic"
                        | "is_ascii_alphanumeric"
                        | "is_ascii_control"
                        | "is_ascii_digit"
                        | "is_ascii_graphic"
                        | "is_ascii_hexdigit"
                        | "is_ascii_lowercase"
                        | "is_ascii_punctuation"
                        | "is_ascii_uppercase"
                        | "is_ascii_whitespace"
                        | "is_control"
                        | "is_lowercase"
                        | "is_numeric"
                        | "is_uppercase"
                        | "is_whitespace"
                        | "to_ascii_lowercase"
                        | "to_ascii_uppercase"
                );
                classifies_char
                    && check.expr_ty(receiver).peel_refs().is_char()
                    && check
                        .type_dependent_def_id(e.hir_id)
                        .is_some_and(|id| {
                            tcx.crate_name(id.krate).as_str() == "core"
                                && tcx.trait_of_assoc(id).is_none()
                        })
                    && scan(receiver)
            }
            E::Unary(op, inner) => {
                matches!(op, UnOp::Not | UnOp::Deref)
                    && !check.is_method_call(e)
                    && scan(inner)
            }
            E::Binary(op, left, right) => {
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
                ) && scalar(left)
                    && scalar(right)
                    && scan(left)
                    && scan(right)
            }
            E::Cast(inner, _) => scalar(inner) && scalar(e) && scan(inner),
            E::Tup(parts) => parts.iter().all(|part| scan(part)),
            E::If(cond, yes, no) => {
                scan(cond) && scan(yes) && no.is_some_and(|no| scan(no))
            }
            E::Block(block, _) => {
                block.stmts.is_empty() && block.expr.is_some_and(|inner| scan(inner))
            }
            E::DropTemps(inner) | E::Use(inner, _) => scan(inner),
            _ => false,
        }
    }

    pub(super) fn pure_total_predicate(&mut self, arg: &'tcx Expr<'tcx>) -> bool {
        let callback_expr = match arg.kind {
            E::Path(ref path)
                if let Res::Local(path_key) = self.check.qpath_res(path, arg.hir_id)
                    && let Some(&local) = self.local_closures.get(&path_key) =>
            {
                local
            }
            _ => arg,
        };
        let E::Closure(closure) = callback_expr.kind else {
            return false;
        };
        let body = self.tcx.hir_body(closure.body);
        Self::pure_total_expr(self.tcx, &self.check, body.value, 0)
    }

    // Between a hash container and an order-free terminal only per-item pure
    // adaptors keep the result independent of the order; `take`, `skip`,
    // `scan` and the like select items by position.
    fn order_free_chain(&mut self, recv: &'tcx Expr<'tcx>) -> bool {
        let mut cursor = recv;
        while let E::MethodCall(segment, next, args, _) = cursor.kind {
            match (segment.ident.as_str(), args) {
                ("keys" | "values" | "iter" | "into_iter", []) => return true,
                ("copied" | "cloned", []) => {}
                ("difference", [_]) => {}
                ("map" | "filter", [callback]) if self.pure_total_predicate(callback) => {}
                _ => return false,
            }
            cursor = next;
        }
        true
    }

    // Construct the owned snapshot state of a shared slice iterator. While
    // that iterator exists Rust forbids mutation of the slice owner, so the
    // snapshot observes exactly the same elements as the original borrow.
    pub(super) fn slice_iter_snapshot(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some(element) = self
            .program
            .types
            .slice_iter_element(self.check.expr_ty(e))
        else {
            return Ok(None);
        };
        let source_ty = self.check.expr_ty(receiver).peel_refs();
        let vector = self.program.types.vec_element(source_ty) == Some(element);
        if let ty::Param(param) = element.kind()
            && (source_ty.is_slice() || vector)
        {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if !self.tcx.type_is_copy_modulo_regions(env, element)
                && !(vector && self.program.functions[&self.key].copies.contains(&param.index))
            {
                return Ok(None);
            }
            self.copy_witness(element)?;
            let element_ty = self.ty(element)?;
            let mut source = self.expr(receiver)?;
            if vector {
                source = format!("({source})[..]");
            }
            return Ok(Some(format!("baSliceCursor<{element_ty}>({source})")));
        }
        if wide_int(element) || !self.program.types.slice_snapshot_element(element) {
            return Ok(None);
        }
        let element_ty = self.ty(element)?;
        let source = self.expr(receiver)?;
        let snapshot = match *source_ty.kind() {
            ty::Adt(def, _) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                format!("({source}).clone()")
            }
            ty::Slice(_) | ty::Array(..) => format!("((({source}).clone())[..]).to_vec()"),
            _ => return Ok(None),
        };
        Ok(Some(self.sequence_snapshot(e, element_ty, snapshot)))
    }

    pub(super) fn sequence_snapshot(
        &mut self,
        e: &Expr<'tcx>,
        element_ty: String,
        snapshot: String,
    ) -> String {
        let n = e.hir_id.local_id.as_u32();
        let data = self.unique_local(format!("baSliceData{n}"));
        let len = self.unique_local(format!("baSliceLen{n}"));
        block(&[
            format!("let {data}: Vec<{element_ty}> = {snapshot}"),
            format!("let {len}: u64 = {data}.len()"),
            format!("({data}, (0u64, {len}))"),
        ])
    }

    // For a shared reference immediately destructured by value, the generated
    // Copy bound and copy_value witness suffice to detach the payload. Do not
    // extend this to forwarding the Option or calling a cloning adapter on it.
    fn slice_payload_copy(&self, call: &'tcx Expr<'tcx>, element: Ty<'tcx>) -> bool {
        let ty::Param(param) = element.kind() else {
            return false;
        };
        let hir::Node::Expr(parent) = self.tcx.parent_hir_node(call.hir_id) else {
            return false;
        };
        let E::Let(binding) = parent.kind else {
            return false;
        };
        self.iterator_method(call, "next")
            && self.check.expr_adjustments(call).is_empty()
            && crate::program::option_ref_copy_param(self.tcx, self.check.expr_ty(call)) == Some(element)
            && self.some_binding(binding.pat).is_some()
            && self.program.functions[&self.key].copies.contains(&param.index)
    }

    // State machine operations of the half-open immutable slice iterator.
    // The vector half is a snapshot taken while the shared Rust borrow made
    // mutation impossible; advancing only changes the cursor and readout is
    // a copy/clone of inert data, matching delivery of a shared reference
    // after reference erasure.
    pub(super) fn slice_terminal(
        &mut self,
        call: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !matches!(name, "next" | "next_back" | "size_hint" | "len" | "peek") {
            return Ok(None);
        }
        let recv_ty = crate::types::reveal_local_iterator(
            self.tcx, self.check.expr_ty(recv).peel_refs(),
        );
        let peekable = self.program.types.slice_peekable_element(recv_ty);
        let (element, field) = if let Some(element) = peekable {
            (element, "")
        } else if name == "peek" {
            return Ok(None);
        } else if let Some(element) = self.program.types.sequence_iter_element(recv_ty) {
            (element, "")
        } else if let Some(element) = self.program.types.copied_slice_element(recv_ty) {
            (element, ".it")
        } else {
            return Ok(None);
        };
        let generic = matches!(element.kind(), ty::Param(_));
        if wide_int(element) || (peekable.is_none() && !generic && !self.program.types.slice_snapshot_element(element)) {
            return Ok(None);
        }
        let n = recv.hir_id.local_id.as_u32();
        if matches!(name, "size_hint" | "len") {
            if !args.is_empty() {
                return Ok(None);
            }
            let base = self.expr(recv)?;
            let cursor = self.unique_local(format!("baSliceCursor{n}"));
            let start = self.unique_local(format!("baSliceStart{n}"));
            let end = self.unique_local(format!("baSliceEnd{n}"));
            let remaining = self.unique_local(format!("baSliceRemaining{n}"));
            let result = if name == "len" {
                remaining.clone()
            } else {
                format!("({remaining}, Option<u64>.Some({remaining}))")
            };
            return Ok(Some(block(&[
                format!("let {cursor} = ({base}){field}.1"),
                format!("let {start}: u64 = {cursor}.0"),
                format!("let {end}: u64 = {cursor}.1"),
                format!(
                    "let {remaining}: u64 = if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}"
                ),
                result,
            ])));
        }
        // The cursor already owns its snapshot. Reading a generic element
        // needs a Copy guarantee and must bypass handwritten Clone.
        if generic {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if !self.tcx.type_is_copy_modulo_regions(env, element)
                && !self.slice_payload_copy(call, element)
            {
                return Ok(None);
            }
        }
        if !args.is_empty()
            || !matches!(
                self.check.expr_ty_adjusted(recv).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let place = if let Some(place) = self.exclusive_place(recv, &mut lines)? {
            place
        } else {
            if self.check.expr_ty(recv).is_ref() {
                return Ok(None);
            }
            let temporary = self.unique_local(format!("baSliceTemporary{n}"));
            lines.push(format!(
                "let {temporary}: {} = {}",
                self.ty(recv_ty)?,
                self.expr(recv)?
            ));
            temporary
        };
        let place = format!("{place}{field}");
        let start = format!("{place}.1.0");
        let end = format!("{place}.1.1");
        let witness = generic.then(|| self.copy_witness(element)).transpose()?;
        let data = format!("{place}.0");
        let read = |index: String| {
            let read = format!("({data})[{index}]");
            if let Some(witness) = &witness {
                format!("{witness}.copy_value({read})")
            } else if self.program.types.is_copy(element)
                && !(peekable.is_some() && element.has_non_region_param())
            {
                read
            } else {
                format!("({read}).clone()")
            }
        };
        let item = self.ty(element)?;
        let value = self.unique_local(format!("baSliceValue{n}"));
        let result = if name == "peek" {
            format!(
                "if {start} >= {end} {{ Option<{item}>.None }} else {{ Option<{item}>.Some({}) }}",
                read(start.clone())
            )
        } else if name == "next" {
            format!(
                "if {start} >= {end} {{ Option<{item}>.None }} else {{ let {value}: {item} = {}
    {start} += 1
    Option<{item}>.Some({value}) }}",
                read(start.clone())
            )
        } else {
            format!(
                "if {start} >= {end} {{ Option<{item}>.None }} else {{ {end} -= 1
    let {value}: {item} = {}
    Option<{item}>.Some({value}) }}",
                read(end.clone())
            )
        };
        lines.push(result);
        Ok(Some(block(&lines)))
    }

    // State machine operations of the standard Enumerate adapter when its
    // inner iterator is an immutable slice snapshot. `count` is the number of
    // front advances and the inner cursor is half-open, which is exactly the
    // observable state of the std adapter for a finite shared slice.
    fn enumerate_slice_terminal(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !matches!(name, "next" | "next_back" | "size_hint") {
            return Ok(None);
        }
        let recv_ty = self.check.expr_ty(recv).peel_refs();
        let Some(element) = self.program.types.enumerate_slice_iter_element(recv_ty) else {
            return Ok(None);
        };
        if wide_int(element) || !self.program.types.slice_snapshot_element(element) {
            return Ok(None);
        }
        let n = recv.hir_id.local_id.as_u32();
        if name == "size_hint" {
            if !args.is_empty() {
                return Ok(None);
            }
            let base = self.expr(recv)?;
            let cursor = self.unique_local(format!("baEnumCursor{n}"));
            let start = self.unique_local(format!("baEnumStart{n}"));
            let end = self.unique_local(format!("baEnumEnd{n}"));
            let remaining = self.unique_local(format!("baEnumRemaining{n}"));
            return Ok(Some(block(&[
                format!("let {cursor} = ({base}).iter.1"),
                format!("let {start}: u64 = {cursor}.0"),
                format!("let {end}: u64 = {cursor}.1"),
                format!(
                    "let {remaining}: u64 = if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}"
                ),
                format!("({remaining}, Option<u64>.Some({remaining}))"),
            ])));
        }
        if !args.is_empty()
            || !matches!(
                self.check.expr_ty_adjusted(recv).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let place = if let Some(place) = self.exclusive_place(recv, &mut lines)? {
            place
        } else {
            if self.check.expr_ty(recv).is_ref() {
                return Ok(None);
            }
            let temporary = self.unique_local(format!("baEnumTemporary{n}"));
            lines.push(format!(
                "let {temporary}: {} = {}",
                self.ty(recv_ty)?,
                self.expr(recv)?
            ));
            temporary
        };
        let start = format!("{place}.iter.1.0");
        let end = format!("{place}.iter.1.1");
        let data = format!("{place}.iter.0");
        let read = |index: String| {
            let read = format!("({data})[{index}]");
            if self.program.types.is_copy(element) {
                read
            } else {
                format!("({read}).clone()")
            }
        };
        let result = match name {
            "next" => {
                let value = self.unique_local(format!("baEnumValue{n}"));
                let index = self.unique_local(format!("baEnumIndex{n}"));
                let item = self.ty(element)?;
                format!(
                    "if {start} >= {end} {{ Option<(u64, {item})>.None }} else {{ let {value}: {item} = {}
    {start} += 1
    let {index}: u64 = {place}.count
    {place}.count += 1
    Option<(u64, {item})>.Some(({index}, {value})) }}",
                    read(start.clone())
                )
            }
            "next_back" => {
                let value = self.unique_local(format!("baEnumValue{n}"));
                let index = self.unique_local(format!("baEnumIndex{n}"));
                let item = self.ty(element)?;
                format!(
                    "if {start} >= {end} {{ Option<(u64, {item})>.None }} else {{ {end} -= 1
    let {value}: {item} = {}
    let {index}: u64 = {place}.count + ({end} - {start})
    Option<(u64, {item})>.Some(({index}, {value})) }}",
                    read(end.clone())
                )
            }
            _ => return Ok(None),
        };
        lines.push(result);
        Ok(Some(block(&lines)))
    }

    // Both for loops and for_each must evaluate the window and width once,
    // before captures, and reject width zero even for an empty receiver.
    pub(super) fn mutable_chunk_setup(
        &mut self,
        base: &'tcx Expr<'tcx>,
        width: &'tcx Expr<'tcx>,
        partial: bool,
        suffix: u32,
        setup: &mut Vec<String>,
    ) -> Result<Option<(MutableSliceChunk, String, bool)>, String> {
        let ty = self.check.expr_ty(base);
        if self.scalar_sequence_element(ty).is_none()
            && self.copy_sequence_element(ty).is_none()
        {
            return Ok(None);
        }
        let mut place_setup = Vec::new();
        let (source_place, len, window, bounded) = if matches!(base.kind, E::Path(_))
            && let Some(alias) = self.mutable_range_alias(base)
        {
            let len = alias.length();
            (alias.base, len, Some((alias.start, alias.end)), false)
        } else if let Some(view) = self.mutable_subslice_view(base, setup)? {
            let len = format!("{view}.len()");
            (view, len, None, true)
        } else {
            let Some(place) = self.exclusive_place(base, &mut place_setup)? else {
                return Err("mutable exact chunks place".into());
            };
            if !place_setup.is_empty() || self.contains_partial_slice(base) {
                return Err("computed mutable exact chunks place".into());
            }
            let len = format!("{place}.len()");
            (place, len, None, false)
        };
        let width_name = self.unique_local(format!("baChunkWidth{suffix}"));
        let total = self.unique_local(format!("baExactChunksLen{suffix}"));
        let current = self.unique_local(format!("baExactChunkIndex{suffix}"));
        setup.push(format!("let {width_name}: u64 = {}", self.expr(width)?));
        setup.push(format!("assert {width_name} > 0"));
        let count = if partial {
            format!("if {len} == 0 {{ 0 }} else {{ ({len} - 1) / {width_name} + 1 }}")
        } else {
            format!("{len} / {width_name}")
        };
        setup.push(format!("let {total}: u64 = {count}"));
        let chunk = MutableSliceChunk { source: source_place, width: width_name, at: current, window };
        Ok(Some((chunk, total, bounded)))
    }

    pub(super) fn mutable_chunk_view(
        &mut self,
        chunk: &MutableSliceChunk,
        binder: &str,
        suffix: u32,
        steps: &mut Vec<String>,
    ) {
        let MutableSliceChunk { source: source_place, width: width_name, window, .. } = chunk;
        let len = window.as_ref().map(|(_, end)| end.clone())
            .unwrap_or_else(|| format!("{source_place}.len()"));
        let start = self.unique_local(format!("baChunkStart{suffix}"));
        let end = self.unique_local(format!("baChunkEnd{suffix}"));
        self.program
            .types
            .helpers
            .borrow_mut()
            .insert("baChunkMut".to_owned());
        steps.push(format!("let {start} = {}", chunk.start()));
        steps.push(format!("let {end} = if {width_name} > {len} - {start} {{ {len} }} else {{ {start} + {width_name} }}"));
        steps.push(format!(
            "let {binder} = baChunkMut(mut {source_place}[{start}..{end}])"
        ));
    }

    // Bind the index and mutable place separately. Building a tuple would
    // detach a mutable element from the slice being written.
    fn mutable_slice_for_each(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let (recv, limit) = if self.iterator_method(recv, "take")
            && let E::MethodCall(_, inner, [count], _) = recv.kind
            && self.iterator_method(inner, "enumerate")
        {
            (inner, Some(count))
        } else {
            (recv, None)
        };
        let parallel = self.rayon_method(recv, "enumerate", "IndexedParallelIterator");
        let enumerated = parallel || self.iterator_method(recv, "enumerate");
        let reversed = self.iterator_method(recv, "rev");
        let iter = if enumerated || reversed {
            let E::MethodCall(_, iter, [], _) = recv.kind else {
                return Ok(None);
            };
            iter
        } else {
            recv
        };
        let iter = self
            .expr_local(iter)
            .filter(|_| parallel)
            .and_then(|key| self.lazy_iterators.remove(&key))
            .unwrap_or(iter);
        let E::MethodCall(_, base, args, _) = iter.kind else { return Ok(None) };
        let Some(id) = self.check.type_dependent_def_id(iter.hir_id) else { return Ok(None) };
        let suffix = recv.hir_id.local_id.as_u32();
        let mut setup = Vec::new();
        let mut steps = Vec::new();
        let (index, value, len) = match args {
            [] if self.inherent_slice_method(id, &["iter_mut"]) => {
                // Let the general pipeline handle custom Deref implementations
                // and ordinary scans that do not need symbolic split offsets.
                let ty = self.check.expr_ty(base).peel_refs();
                if !(ty.is_slice() || ty.is_array() || self.program.types.vec_element(ty).is_some())
                    || (!enumerated && !reversed && self.mutable_range_alias(base).is_none())
                {
                    return Ok(None);
                }
                let index = self.unique_local(format!("baMutIndex{suffix}"));
                let Some((place, len)) = self.mutable_iteration_place(base, &mut setup, &index)? else {
                    return Ok(None);
                };
                (index, place, len)
            }
            [width] if limit.is_none() && enumerated && if parallel {
                self.rayon_method(iter, "par_chunks_mut", "ParallelSliceMut")
            } else {
                self.inherent_slice_method(id, &["chunks_mut"])
            } => {
                let Some((chunk, len, _)) =
                    self.mutable_chunk_setup(base, width, true, suffix, &mut setup)?
                else {
                    return Ok(None);
                };
                let binder = self.unique_local(format!("baChunk{suffix}"));
                self.mutable_chunk_view(&chunk, &binder, suffix, &mut steps);
                (chunk.at, binder, len)
            }
            _ => return Ok(None),
        };
        let len = if let Some(count) = limit {
            let available = self.unique_local(format!("baMutAvailable{suffix}"));
            let take = self.unique_local(format!("baMutTake{suffix}"));
            let bound = self.unique_local(format!("baMutBound{suffix}"));
            setup.push(format!("let {available}: u64 = {len}"));
            setup.push(format!("let {take}: u64 = {}", self.expr(count)?));
            setup.push(format!("let {bound} = if {take} < {available} {{ {take} }} else {{ {available} }}"));
            bound
        } else {
            len
        };
        let body = if enumerated {
            self.mutable_pair_callback(callback, &index, &value, &mut setup)?
        } else {
            self.iterator_callback(callback, &[&value], &mut setup)?
        };
        if reversed {
            setup.push(format!("let {index}: u64 = {len}"));
            let body = block(&[format!("{index} -= 1"), body]);
            setup.push(format!("while {index} > 0 {body}"));
        } else {
            steps.push(body);
            setup.push(format!("for {index} in 0..{len} {}", block(&steps)));
        }
        Ok(Some(block(&setup)))
    }

    fn mutable_pair_callback(
        &mut self,
        callback: &'tcx Expr<'tcx>,
        index: &str,
        value: &str,
        setup: &mut Vec<String>,
    ) -> Code {
        let closure = match callback.kind {
            E::Closure(closure) => closure,
            E::Path(ref path)
                if let Res::Local(key) = self.check.qpath_res(path, callback.hir_id)
                    && let Some(local) = self.local_closures.get(&key)
                    && let E::Closure(closure) = local.kind
                    && self.tcx.closure_captures(closure.def_id).is_empty() => closure,
            _ => return Err("mutable enumerate callback".into()),
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return Err("mutable enumerate arity".into()) };
        let PatKind::Tuple([left, right], dots) = param.pat.kind else {
            return Err("mutable enumerate pair".into());
        };
        if dots.as_opt_usize().is_some() || ![left, right].iter().all(|pat| {
            matches!(pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None) | PatKind::Wild)
        }) {
            return Err("mutable enumerate binding".into());
        }
        self.inline_iterator_closure(closure, [(left, index), (right, value)], setup)
    }

    // State machine operations of the primitive unsigned integer range
    // iterator. The range itself is already represented as its `(start, end)`
    // payload, so advancing it is exact when the receiver is an exclusive
    // place, or when the receiver is an unobservable owned temporary. `nth`
    // distances use usize in Rust; widening the unsigned bounds
    // avoids both overflow in the bound type and narrowing of the count.
    fn integer_range_terminal(
        &mut self,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !matches!(
            name,
            "next" | "next_back" | "size_hint" | "nth" | "nth_back"
        ) {
            return Ok(None);
        }
        let range_ty = self.check.expr_ty(recv).peel_refs();
        if !self.program.types.integer_range(range_ty) {
            return Ok(None);
        }
        let ty::Adt(_, range_args) = range_ty.kind() else {
            return Ok(None);
        };
        let bound_ty = range_args.type_at(0);
        if !matches!(bound_ty.kind(), ty::Uint(_)) {
            return Ok(None);
        }
        let bound = self.ty(bound_ty)?;
        let widen = |text: String| {
            if bound == "u64" {
                text
            } else {
                format!("({text}).to_u64()")
            }
        };
        let narrow = |text: String| {
            if bound == "u64" {
                text
            } else {
                format!("({text}).to_{bound}()")
            }
        };

        if name == "size_hint" {
            if !args.is_empty() {
                return Ok(None);
            }
            let mut setup = Vec::new();
            let n = recv.hir_id.local_id.as_u32();
            let range = self.unique_local(format!("baRangeState{n}"));
            let start = self.unique_local(format!("baRangeStart{n}"));
            let end = self.unique_local(format!("baRangeEnd{n}"));
            let remaining = self.unique_local(format!("baRangeRemaining{n}"));
            let value = self.expr(recv)?;
            setup.push(format!("let {range}: ({bound}, {bound}) = {value}"));
            setup.push(format!(
                "let {start}: u64 = {}",
                widen(format!("{range}.0"))
            ));
            setup.push(format!(
                "let {end}: u64 = {}",
                widen(format!("{range}.1"))
            ));
            setup.push(format!(
                "let {remaining}: u64 = if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}"
            ));
            setup.push(format!("({remaining}, Option<u64>.Some({remaining}))"));
            return Ok(Some(block(&setup)));
        }

        let adjusted = self.check.expr_ty_adjusted(recv);
        if !matches!(adjusted.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let n = recv.hir_id.local_id.as_u32();
        let place = if let Some(place) = self.exclusive_place(recv, &mut lines)? {
            place
        } else {
            // A field, index or dereference may still designate an observable
            // place even when exclusive_place cannot lower its writeback.
            if self.check.expr_ty(recv).is_ref()
                || matches!(recv.kind, E::Path(_) | E::Index(..) | E::Field(..) | E::Unary(..))
            {
                return Ok(None);
            }
            let temporary = self.unique_local(format!("baRangeTemporary{n}"));
            let value = self.expr(recv)?;
            lines.push(format!("let {temporary}: ({bound}, {bound}) = {value}"));
            temporary
        };
        let value = self.unique_local(format!("baRangeValue{n}"));
        let result = match (name, args) {
            ("next", []) => format!(
                "if {place}.0 >= {place}.1 {{ Option<{bound}>.None }} else {{ let {value}: {bound} = {place}.0\n    {place}.0 += 1\n    Option<{bound}>.Some({value}) }}"
            ),
            ("next_back", []) => format!(
                "if {place}.0 >= {place}.1 {{ Option<{bound}>.None }} else {{ {place}.1 -= 1\n    Option<{bound}>.Some({place}.1) }}"
            ),
            ("nth" | "nth_back", [count]) => {
                let count_local = self.unique_local(format!("baRangeCount{n}"));
                let start = self.unique_local(format!("baRangeStart{n}"));
                let end = self.unique_local(format!("baRangeEnd{n}"));
                let remaining = self.unique_local(format!("baRangeRemaining{n}"));
                let wide_value = self.unique_local(format!("baRangeWideValue{n}"));
                lines.push(format!("let {count_local}: u64 = {}", self.expr(count)?));
                lines.push(format!("let {start}: u64 = {}", widen(format!("{place}.0"))));
                lines.push(format!("let {end}: u64 = {}", widen(format!("{place}.1"))));
                lines.push(format!(
                    "let {remaining}: u64 = if {start} >= {end} {{ 0u64 }} else {{ {end} - {start} }}"
                ));
                let (cursor, limit, selected, next) = if name == "nth" {
                    (0, 1, format!("{start} + {count_local}"), narrow(format!("{wide_value} + 1")))
                } else {
                    (1, 0, format!("{end} - {count_local} - 1"), value.clone())
                };
                format!(
                    "if {count_local} >= {remaining} {{ {place}.{cursor} = {place}.{limit}\n    Option<{bound}>.None }} else {{ let {wide_value}: u64 = {selected}\n    let {value}: {bound} = {}\n    {place}.{cursor} = {next}\n    Option<{bound}>.Some({value}) }}",
                    narrow(wide_value.clone())
                )
            }
            _ => return Ok(None),
        };
        lines.push(result);
        Ok(Some(block(&lines)))
    }

    // Only the standard UTF-16 encoders can be consumed eagerly here.
    // Their next() and u16 comparisons have no observable effects.
    fn utf16_comparison(
        &mut self,
        e: &'tcx Expr<'tcx>,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let source = |operand: &'tcx Expr<'tcx>| match operand.kind {
            E::MethodCall(_, text, [], _)
                if self.is_text_call(operand, &["encode_utf16"])
                    && self.check.expr_ty(text).peel_refs().is_str() => Some(text),
            _ => None,
        };
        let (Some(left), Some(right)) = (source(left), source(right)) else {
            return Ok(None);
        };
        self.helper("baUtf16");
        let a = self.unique_local("baLeftUnits".into());
        let b = self.unique_local("baRightUnits".into());
        let at = self.unique_local("baUnitIndex".into());
        let order = self.ty(self.check.expr_ty(e))?;
        Ok(Some(block(&[
            format!("let {a} = baUtf16({})", self.expr(left)?),
            format!("let {b} = baUtf16({})", self.expr(right)?),
            format!("let {at}: u64 = 0"),
            format!("while {at} < {a}.len() && {at} < {b}.len() && {a}[{at}] == {b}[{at}] {{ {at} += 1 }}"),
            format!(
                "if {at} == {a}.len() && {at} == {b}.len() {{ {order}.Equal }} \
                 else if {at} == {a}.len() || ({at} < {b}.len() && {a}[{at}] < {b}[{at}]) {{ {order}.Less }} \
                 else {{ {order}.Greater }}"
            ),
        ])))
    }

    // A local transparent ordered-map wrapper may implement FromIterator by
    // forwarding its only field to the inner ordered map. Prove that forwarding
    // from the implementation body; then collecting into the wrapper is the
    // same sequence of ordered insertions as collecting into the inner map.
    fn collect_tree_map_parts(
        &self,
        out: Ty<'tcx>,
    ) -> Option<(Ty<'tcx>, Ty<'tcx>, String, Option<(String, String)>)> {
        if let Some((key, value)) = self.program.types.tree_map_parts(out) {
            return Some((key, value, self.ty(out).ok()?, None));
        }
        let ty::Adt(def, args) = out.kind() else {
            return None;
        };
        if !def.is_struct() || def.all_fields().count() != 1 || def.has_dtor(self.tcx) {
            return None;
        }
        let field = def.all_fields().next()?;
        let field_ty = self
            .tcx
            .type_of(field.did)
            .instantiate(self.tcx, args)
            .skip_normalization();
        let (key, value) = self.program.types.tree_map_parts(field_ty)?;
        let from_trait = self
            .tcx
            .get_diagnostic_item(sym::FromIterator)
            .or_else(|| {
                self.tcx.all_local_trait_impls(()).keys().copied().find(|tr| {
                    matches!(
                        self.tcx.def_path_str(*tr).as_str(),
                        "core::iter::traits::collect::FromIterator" | "core::iter::FromIterator" | "std::iter::FromIterator"
                    )
                })
            })?;
        let from_iter = self
            .tcx
            .associated_items(from_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "from_iter")?
            .def_id;
        let erased_out = self.tcx.erase_and_anonymize_regions(out);
        let mut implementations = self.tcx.all_impls(from_trait).filter(|&imp| {
            let self_ty = self.tcx.type_of(imp).instantiate_identity().skip_normalization();
            self.tcx.erase_and_anonymize_regions(self_ty) == erased_out
        });
        let imp = implementations.next()?;
        if implementations.next().is_some() || !imp.is_local() {
            return None;
        }
        let implemented = self.tcx.impl_item_implementor_ids(imp);
        let method = *implemented.get(&from_iter)?;
        let local = method.as_local()?;
        let body = self.tcx.hir_body_owned_by(local);
        let [param] = body.params else {
            return None;
        };
        let PatKind::Binding(_, input_key, _, None) = param.pat.kind else {
            return None;
        };
        let mut tail = body.value;
        loop {
            match tail.kind {
                E::Use(inner, _) | E::DropTemps(inner) => tail = inner,
                E::Block(block, None) if block.stmts.is_empty() && block.expr.is_some() => {
                    tail = block.expr.unwrap();
                }
                _ => break,
            }
        }
        let check = self.tcx.typeck(local);
        if check.expr_ty(tail) != out {
            return None;
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
            return None;
        };
        if fields.len() != 1 {
            return None;
        }
        let mut forwarded = fields[0].expr;
        loop {
            match forwarded.kind {
                E::Use(inner, _) | E::DropTemps(inner) => forwarded = inner,
                E::Block(block, None) if block.stmts.is_empty() && block.expr.is_some() => {
                    forwarded = block.expr.unwrap();
                }
                _ => break,
            }
        }
        if check.expr_ty(forwarded) != field_ty {
            return None;
        }
        let E::Call(callee, [argument]) = forwarded.kind else {
            return None;
        };
        let target = check.type_dependent_def_id(forwarded.hir_id).or({
            if let E::Path(ref path) = callee.kind {
                match check.qpath_res(path, callee.hir_id) {
                    Res::Def(hir::def::DefKind::AssocFn, id) => Some(id),
                    _ => None,
                }
            } else {
                None
            }
        });
        if target != Some(from_iter) {
            return None;
        }
        let E::Path(hir::QPath::Resolved(None, path)) = argument.kind else {
            return None;
        };
        if !matches!(path.res, Res::Local(hir_id) if hir_id == input_key) {
            return None;
        }
        let field_name = ident(field.name);
        if field.name.as_str().chars().next().is_some_and(|c| c.is_ascii_digit()) {
            return None;
        }
        Some((
            key,
            value,
            self.ty(field_ty).ok()?,
            Some((self.ty(out).ok()?, field_name)),
        ))
    }

    pub(super) fn zip_item_dereferenced(&self, key: hir::HirId, body: &'tcx Expr<'tcx>) -> bool {
        // An iterator item may outlive the callback in Rust. Only dereference
        // it in place, never bind or pass the reference itself.
        struct Uses<'a, 'tcx> {
            key: hir::HirId,
            check: &'a Checked<'tcx>,
            escapes: bool,
        }
        impl<'tcx> Visitor<'tcx> for Uses<'_, 'tcx> {
            fn visit_pat(&mut self, pat: &'tcx Pat<'tcx>) {
                self.escapes |= matches!(pat.kind, PatKind::Binding(mode, ..)
                    if mode != hir::BindingMode::NONE && mode != hir::BindingMode::MUT);
                intravisit::walk_pat(self, pat);
            }

            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                let is_item = |e: &Expr<'_>| matches!(e.kind, E::Path(hir::QPath::Resolved(_, path))
                    if path.res == Res::Local(self.key));
                if matches!(expr.kind, E::Unary(UnOp::Deref, inner) if is_item(inner)) {
                    self.escapes |= !self.check.expr_adjustments(expr).is_empty();
                    return;
                }
                self.escapes |= is_item(expr) || matches!(expr.kind, E::Closure(..) | E::AddrOf(..));
                intravisit::walk_expr(self, expr);
            }
        }
        let mut uses = Uses { key, check: &self.check, escapes: false };
        uses.visit_expr(body);
        !uses.escapes
    }

    // Keep the exclusive half of a zip as a place. Materializing the pair
    // would detach writes from the slice, even when both elements are Copy.
    fn mutable_zip_for_each(
        &mut self,
        zip: &'tcx Expr<'tcx>,
        target: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Closure(closure) = callback.kind else {
            return Err("mutable zip callback".into());
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return Err("mutable zip arity".into());
        };
        let PatKind::Tuple([left, right], dots) = param.pat.kind else {
            return Err("mutable zip pair".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = left.kind else {
            return Err("mutable zip binding".into());
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let mut explicit_iter_source = None;
        let source_ty = if let E::MethodCall(_, iter_receiver, [], _) = source.kind
            && matches!(iter_receiver.kind, E::Path(_))
            && self
                .check
                .type_dependent_def_id(source.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
        {
            let receiver_ty = self.check.expr_ty(iter_receiver).peel_refs();
            let element = match receiver_ty.kind() {
                ty::Slice(element) | ty::Array(element, _) => Some(*element),
                ty::Adt(def, args)
                    if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(args) => Some(args.type_at(0)),
                _ => None,
            };
            if let Some(element) = element {
                explicit_iter_source = Some((iter_receiver, element));
                Ty::new_slice(self.tcx, element)
            } else if let Some(field) = self.deref_vec_field(receiver_ty, false)
                && let ty::Adt(def, args) = receiver_ty.kind()
                && let Some(field_def) = def.non_enum_variant().fields.iter().find(|f| ident(f.name) == field)
                && let field_ty = field_def.ty(self.tcx, args).skip_normalization()
                && let ty::Adt(vec_def, vec_args) = field_ty.kind()
                && self.tcx.is_diagnostic_item(sym::Vec, vec_def.did())
                && self.program.types.global_allocator(vec_args)
            {
                let element = vec_args.type_at(0);
                explicit_iter_source = Some((iter_receiver, element));
                Ty::new_slice(self.tcx, element)
            } else {
                self.check.expr_ty(source)
            }
        } else {
            self.check.expr_ty(source)
        };
        let (element, owned_vec) = if let ty::Slice(element) = *source_ty.peel_refs().kind() {
            (element, false)
        } else if let Some(element) = self.scalar_sequence_element(source_ty)
            && self.program.types.vec_element(source_ty).is_some()
        {
            (element, true)
        } else {
            return Err("mutable zip shared slice".into());
        };
        let plain_shared_binding = !owned_vec
            && matches!(right.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            && matches!(self.check.pat_ty(right).kind(), ty::Ref(_, _, hir::Mutability::Not));
        let right_binding = if owned_vec || plain_shared_binding {
            matches!(right.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
        } else {
            matches!(right.kind, PatKind::Ref(inner, ..)
                if matches!(inner.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)))
        };
        if dots.as_opt_usize().is_some()
            || !right_binding
            || !matches!(self.check.pat_ty(left).kind(), ty::Ref(_, item, hir::Mutability::Mut)
                if self.tcx.type_is_copy_modulo_regions(env, *item))
            || !self.tcx.type_is_copy_modulo_regions(env, element)
            || self.tcx.closure_captures(closure.def_id).iter().any(|capture| {
                !capture.is_by_ref() && !self.tcx.type_is_copy_modulo_regions(env, capture.place.base_ty)
            })
        {
            return Err("mutable zip requires Copy elements and captures".into());
        }
        let right_key = match right.kind {
            PatKind::Binding(_, key, _, None) => Some(key),
            PatKind::Ref(inner, ..)
                if matches!(inner.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)) =>
            {
                let PatKind::Binding(_, key, _, None) = inner.kind else {
                    return Err("mutable zip binding".into());
                };
                Some(key)
            }
            _ => None,
        };
        if !self.zip_item_dereferenced(key, body.value) {
            return Err("escaping mutable zip item".into());
        }
        if plain_shared_binding
            && let Some(shared_key) = right_key
        {
            // A plain shared zip binding is a reference in Rust. Passing the
            // copied element is exact only when every use dereferences it or
            // autoderefs it into an inherent primitive method; neither use
            // can observe the reference identity or lifetime.
            struct SharedUses<'a, 'tcx> {
                key: hir::HirId,
                lower: &'a crate::lower::Lower<'a, 'tcx>,
                escapes: bool,
            }
            impl<'tcx> Visitor<'tcx> for SharedUses<'_, 'tcx> {
                fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                    let is_item = |e: &Expr<'_>| matches!(e.kind, E::Path(hir::QPath::Resolved(_, path))
                        if path.res == Res::Local(self.key));
                    if matches!(expr.kind, E::Unary(UnOp::Deref, inner) if is_item(inner))
                        && self.lower.check.expr_adjustments(expr).is_empty()
                    {
                        return;
                    }
                    if let E::MethodCall(_, receiver, args, _) = expr.kind
                        && is_item(receiver)
                        && let Some(id) = self.lower.check.type_dependent_def_id(expr.hir_id)
                        && self.lower.tcx.trait_of_assoc(id).is_none()
                        && !id.is_local()
                        && matches!(self.lower.tcx.crate_name(id.krate).as_str(), "core" | "std")
                        && self.lower.check.expr_ty_adjusted(receiver).peel_refs().is_primitive()
                    {
                        for arg in args {
                            self.visit_expr(arg);
                        }
                        return;
                    }
                    if is_item(expr) {
                        self.escapes = true;
                        return;
                    }
                    intravisit::walk_expr(self, expr);
                }
            }
            let mut shared = SharedUses { key: shared_key, lower: self, escapes: false };
            shared.visit_expr(body.value);
            if shared.escapes {
                return Err("escaping shared zip item".into());
            }
        }
        let mut setup = Vec::new();
        let place = if let Some(place) = self.whole_vec_deref_place(target, &mut setup, true)? {
            place
        } else {
            self.exclusive_place(target, &mut setup)?.ok_or("mutable zip place")?
        };
        let other = if let Some((iter_receiver, _)) = explicit_iter_source {
            if let Some(place) = self.whole_vec_deref_place(iter_receiver, &mut setup, false)? {
                place
            } else if self.reads_rebindable_ref(iter_receiver) {
                let other = self.unique_local("baZipSource".into());
                setup.push(format!("let {other} = {}", self.expr(iter_receiver)?));
                other
            } else {
                self.expr(iter_receiver)?
            }
        } else if matches!(element.kind(), ty::Alias(..)) && matches!(source.kind, E::MethodCall(..)) {
            self.projected_slice_snapshot(source, element, &mut setup)?
        } else {
            let other = self.unique_local("baZipSource".into());
            setup.push(format!("let {other} = {}", self.expr(source)?));
            other
        };
        let len = self.zip_length(zip, &format!("{place}.len()"), &format!("{other}.len()"), None, &mut setup)?;
        let index = self.unique_local("baZipIndex".into());
        let slot = format!("{place}[{index}]");
        let item = format!("{other}[{index}]");
        let step = self.inline_iterator_closure(
            closure,
            [(left, slot.as_str()), (right, item.as_str())],
            &mut setup,
        )?;
        setup.push(format!("for {index} in 0..{len} {}", block(&[step])));
        Ok(block(&setup))
    }

    // A specialization can use next only when rustc selects the default
    // fold. Use a private copy so advancing it cannot mutate the caller.
    fn default_tuple_fold(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let iterator = self.check.expr_ty(receiver);
        if !matches!(iterator.kind(), ty::Adt(def, _) if def.did().is_local())
            || !self.program.types.is_copy(iterator)
            || self.expr_local(receiver).is_none()
            || !self.check.expr_adjustments(receiver).is_empty()
        {
            return Ok(None);
        }
        let E::Closure(closure) = callback.kind else { return Ok(None) };
        let [_, row] = self.tcx.hir_body(closure.body).params else { return Ok(None) };
        let item = self.check.pat_ty(row.pat);
        if !matches!(item.kind(), ty::Tuple(fields) if !fields.is_empty()
            && fields.iter().all(|t| t.is_primitive() && !wide_int(t)))
            || self.tuple_fold_body(callback, item).is_err()
        {
            return Ok(None);
        }
        let fold = self.check.type_dependent_def_id(expr.hir_id).ok_or("fold method")?;
        let site = self.check.node_args(expr.hir_id);
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let selected = ty::Instance::try_resolve(self.tcx, env, fold, site).ok().flatten();
        if site.type_at(0) != iterator || selected.is_none_or(|instance| instance.def_id() != fold) {
            return Err("unproven default fold".into());
        }
        let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext)
            .ok_or("missing iterator next")?;
        let (target, types) = self.resolved(next, self.tcx.mk_args(&[iterator.into()]));
        if !target.is_local() || track_caller(self.tcx, target) {
            return Err("unsupported next".into());
        }
        let suffix = expr.hir_id.local_id.as_u32();
        let cursor = self.unique_local(format!("baIterator{suffix}"));
        let binder = self.unique_local(format!("baItem{suffix}"));
        let mut setup = vec![format!(
            "let {cursor}: {} = {}", self.ty(iterator)?, self.value(receiver)?
        )];
        let key = self.call_key(target, types)?;
        let next = self.invoke_instantiated(
            key, &[receiver], None, Some(types), Some(&[&cursor]), None,
        )?;
        let update = self.iterator_callback(callback, &["()", &binder], &mut setup)?;
        setup.push(Self::opaque_loop(&next, &binder, &[update]));
        Ok(Some(block(&setup)))
    }

    // Joining consults size_hint after the first element. Only elide this
    // allocation hint for standard adapters forwarding an inert slice length.
    pub(super) fn inert_slice_size_hint(&self, ty: Ty<'tcx>) -> bool {
        if self.program.types.slice_iter_element(ty).is_some() {
            return true;
        }
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        self.tcx.crate_name(def.did().krate).as_str() == "core"
            && matches!(
                self.tcx.def_path_str(def.did()).as_str(),
                "core::iter::adapters::map::Map" | "std::iter::Map"
                    | "core::iter::adapters::take::Take" | "std::iter::Take"
            )
            && self.inert_slice_size_hint(args.type_at(0))
    }

    // A single-use Option can transfer its payload into the fold instead
    // of materializing an alias for Some(&T). The only use of that alias
    // must be the proved closure factory in the assignment below.
    pub(super) fn conditional_tuple_fold(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Let(test) = cond.kind else {
            return Ok(None);
        };
        let Some(binding) = self.some_binding(test.pat) else {
            return Ok(None);
        };
        let E::MethodCall(_, option, [], _) = test.init.kind else {
            return Ok(None);
        };
        let Some(owner) = self.expr_local(option) else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(test.init.hir_id) else {
            return Ok(None);
        };
        let E::Block(branch, None) = yes.kind else {
            return Ok(None);
        };
        let ([stmt], None) = (branch.stmts, branch.expr) else {
            return Ok(None);
        };
        let hir::StmtKind::Semi(assign) = stmt.kind else {
            return Ok(None);
        };
        let E::Assign(place, call, _) = assign.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, mapped, [seed, callback], _) = call.kind else {
            return Ok(None);
        };
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let E::Block(root, _) = body.value.kind else {
            return Ok(None);
        };
        if !self.is_option_method(method)
            || self.tcx.item_name(method).as_str() != "as_ref"
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(option))
            || !self.check.expr_adjustments(test.init).is_empty()
            || !self.check.expr_adjustments(call).is_empty()
            || !self
                .program
                .types
                .option_payload(self.check.expr_ty(option))
                .is_some_and(|item| matches!(item.kind(), ty::Param(_)))
            || !self.single_local_use(root, owner)
            || !self.single_local_use(branch, binding)
            || self.expr_local(place).is_none()
            || self.expr_local(place) != self.expr_local(seed)
            || !root.stmts.iter().any(|stmt| match stmt.kind {
                hir::StmtKind::Expr(e) | hir::StmtKind::Semi(e) => {
                    matches!(e.kind, E::If(c, _, _) if c.hir_id == cond.hir_id)
                }
                _ => false,
            })
        {
            return Ok(None);
        }
        let Some(fold) = self.mapped_tuple_fold(call, mapped, seed, callback, Some(binding))?
        else {
            return Ok(None);
        };
        let subject = self.expr(option)?;
        let head = self.local_name(binding);
        let target = self.expr(place)?;
        let update = block(&[format!("{target} = {fold}")]);
        Ok(Some(format!("if {subject} is .Some({head}) {update}")))
    }

    // Map::fold delegates to the source's own fold. Carry the captured
    // element with the accumulator so the callback never lends a local
    // view to the result. In particular, do not replace a custom fold
    // with next: nested maps must clone the inner elements first.
    fn mapped_tuple_fold(
        &mut self,
        call: &'tcx Expr<'tcx>,
        mapped: &'tcx Expr<'tcx>,
        seed: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        borrowed: Option<hir::HirId>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, source, [adapter], _) = mapped.kind else {
            return Ok(None);
        };
        let E::Call(factory, [argument]) = adapter.kind else {
            return Ok(None);
        };
        let E::Path(ref path) = factory.kind else {
            return Ok(None);
        };
        let Res::Def(DefKind::Fn, id) = self.check.qpath_res(path, factory.hir_id) else {
            return Ok(None);
        };
        let key = Key::original(id);
        let Some(factory_fn) = self.program.functions.get(&key) else {
            return Ok(None);
        };
        let Some(closure) = &factory_fn.tuple_closure else {
            return Ok(None);
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, reducer) = callback.kind else {
            return Ok(None);
        };
        let head = match (argument.kind, borrowed) {
            (E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place), None) => place,
            (E::Path(_), Some(binding)) if self.expr_local(argument) == Some(binding) => argument,
            _ => return Ok(None),
        };
        let ty::Param(param) = self.check.expr_ty(reducer).kind() else {
            return Ok(None);
        };
        let cursor = self.check.expr_ty(source);
        let acc = self.check.expr_ty(seed);
        let element = self.check.node_args(factory.hir_id).type_at(0);
        let caller = &self.program.functions[&self.key];
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let E::Block(root, _) = body.value.kind else {
            return Ok(None);
        };
        let Some(prefix) = self.expr_local(head) else {
            return Ok(None);
        };
        // In the loop, require a fresh by-value payload on every iteration.
        // One syntactic use alone would allow a loan from outside the loop.
        if borrowed.is_none() {
            let Some(branch) =
                self.tcx
                    .hir_parent_iter(call.hir_id)
                    .find_map(|(_, node)| match node {
                        hir::Node::Expr(e) if matches!(e.kind, E::If(..) | E::Loop(..)) => Some(e),
                        _ => None,
                    })
            else {
                return Ok(None);
            };
            let E::If(cond, _, _) = branch.kind else {
                return Ok(None);
            };
            let E::Let(test) = cond.kind else {
                return Ok(None);
            };
            if self.some_binding(test.pat) != Some(prefix)
                || !self.iterator_method(test.init, "next")
            {
                return Ok(None);
            }
        }
        if self.key.args.is_some()
            || !self.iterator_method(call, "fold")
            || !self.iterator_method(mapped, "map")
            || !matches!(cursor.kind(), ty::Adt(def, _) if def.did().is_local())
            || !matches!(acc.kind(), ty::Param(_))
            || !matches!(element.kind(), ty::Param(_))
            || self.check.expr_ty(head).peel_refs() != element
            || (borrowed.is_none() && self.check.expr_ty(head) != element)
            || !self.single_local_use(root, prefix)
            || !caller
                .callables
                .get(&param.index)
                .is_some_and(|f| f.moves == [true, true])
            || [source, head, reducer, seed]
                .iter()
                .any(|e| self.expr_local(e).is_none())
            || [source, reducer, seed, callback, mapped, adapter]
                .iter()
                .any(|e| !self.check.expr_adjustments(e).is_empty())
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(head))
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(argument))
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let map = self
            .check
            .type_dependent_def_id(mapped.hir_id)
            .ok_or("map method")?;
        if self.resolve(map, mapped.hir_id) != map || track_caller(tcx, id) {
            return Err("custom tuple map".into());
        }
        let item = recv_item(tcx, env, cursor).ok_or("tuple source item")?;
        let ty::Tuple(fields) = item.kind() else {
            return Ok(None);
        };
        if fields.is_empty() || fields.iter().any(|t| t != element) {
            return Ok(None);
        }
        let fold = self
            .check
            .type_dependent_def_id(call.hir_id)
            .ok_or("fold method")?;
        let site = self.check.node_args(call.hir_id);
        // Resolve dispatch on the unmapped receiver. The reducer passed
        // below replaces the method's two type parameters in Blood.
        let args = tcx.mk_args(&[cursor.into(), site[1], site[2]]);
        let (target, _) = self.resolved(fold, args);
        let inner = Key::original(target);
        let function = self
            .program
            .functions
            .get(&inner)
            .ok_or("missing tuple fold")?;
        let implements_fold = |id| {
            tcx.opt_associated_item(id)
                .and_then(|i| i.trait_item_def_id())
                == Some(fold)
        };
        if target == self.key.id
            || !target.is_local()
            || track_caller(tcx, target)
            || !implements_fold(self.id)
            || !implements_fold(target)
            || function.callables.len() != 1
            || !function.callables.values().all(|f| f.moves == [true, true])
            || function.params.len() != 3
            || !function.effects.mutable.is_empty()
            || !function.effects.fails.is_empty()
            || !function.effects.needs.is_empty()
        {
            return Err("unsupported tuple fold".into());
        }
        for (target, arity) in [(inner, 3), (key, 1)] {
            self.calls.push(Call {
                target,
                handles_error: false,
                origins: vec![None; arity],
            });
        }
        // The inner fold carries the prefix next to the accumulator.
        let carried = Ty::new_tup(tcx, &[acc, element]);
        let (_, actual) = self.resolved(fold, tcx.mk_args(&[cursor.into(), carried.into(), site[2]]));
        self.propagation_edges.borrow_mut().push((inner, actual));
        let source = self.expr(source)?;
        let head = self.expr(head)?;
        let seed = self.expr(seed)?;
        let reducer = self.expr(reducer)?;
        let acc = self.ty(acc)?;
        let element = self.ty(element)?;
        let item = self.ty(item)?;
        let state = self.unique_local("baState".into());
        let row = self.unique_local("baRow".into());
        let value = self.unique_local("baValue".into());
        let prefix = self.unique_local("baPrefix".into());
        let next = self.unique_local("baNext".into());
        let result = self.unique_local("baResult".into());
        let output = self.unique_local("baOutput".into());
        let pair = format!("({acc}, {element})");
        let make = &factory_fn.name;
        let reduce = &function.name;
        Ok(Some(format!("{{
    let {result} = {reduce}(move {source}, move (move {seed}, move {head}), {{ (move {state}: {pair}, move {row}: {item}) -> {pair} => {{
        let ({value}, {prefix}) = move {state}
        let {next} = baInvoke_{closure}<{element}>({make}<{element}>({prefix}), move {row})
        ({reducer}(move {value}, move {next}), move {prefix})
    }} }})
    let ({output}, _) = move {result}
    {output}
}}")))
    }

    // A zipped pair of owned vectors supplies owned closure arguments.
    // Keep them separate so the callback can move either value without
    // cloning an indexed element or requiring a Copy bound.
    fn owned_zip_map_collect(
        &mut self,
        e: &'tcx Expr<'tcx>,
        map: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, zip, [callback], _) = map.kind else { return Ok(None) };
        let E::MethodCall(_, left, [right], _) = zip.kind else { return Ok(None) };
        let Some((source, input)) = self.owned_vec_into_iter(left) else { return Ok(None) };
        let ty::Adt(right_def, right_args) = self.check.expr_ty(right).kind() else { return Ok(None) };
        let ty::Adt(out, args) = self.check.expr_ty(e).kind() else { return Ok(None) };
        let E::Closure(closure) = callback.kind else { return Ok(None) };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return Ok(None) };
        let PatKind::Tuple([a, b], dots) = param.pat.kind else { return Ok(None) };
        if !self.iterator_method(map, "map")
            || !self.iterator_method(zip, "zip")
            || !self.tcx.is_diagnostic_item(sym::Vec, right_def.did())
            || !self.tcx.is_diagnostic_item(sym::Vec, out.did())
            || !self.program.types.global_allocator(right_args)
            || !self.program.types.global_allocator(args)
            || !self.check.expr_adjustments(right).is_empty()
            || dots.as_opt_usize().is_some()
            || ![a, b].iter().all(|pat| matches!(pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)))
            || ![input, right_args.type_at(0), args.type_at(0)].iter().all(|&ty| !self.program.types.borrowed(ty))
            || !matches!(right_args.type_at(0).kind(), ty::Param(_) | ty::Alias(..))
            || !input.ty_adt_def().is_some_and(|def| def.did().is_local() && def.is_struct() && !def.has_dtor(self.tcx))
        {
            return Ok(None);
        }
        let mut lines = Vec::new();
        let lhs = self.collection(source, true, &mut lines)?;
        let rhs = self.collection(right, true, &mut lines)?;
        let x = self.unique_local("baZipLeft".into());
        let y = self.unique_local("baZipRight".into());
        let acc = self.unique_local("baZipItems".into());
        self.owned_move_items.extend([a.hir_id, b.hir_id]);
        let value = self.inline_iterator_closure(closure, [(a, x.as_str()), (b, y.as_str())], &mut lines)?;
        lines.push(format!("let {acc}: {} = []", self.ty(self.check.expr_ty(e))?));
        lines.push(format!("{rhs}.reverse()"));
        lines.push(format!("for {x} in move {lhs} {}", block(&[
            format!("let {y} = match (try {rhs}.pop()) {{ .Ok(v) => v, .Err(_) => break }}"),
            format!("{acc}.push(move {value})"),
        ])));
        lines.push(acc);
        Ok(Some(block(&lines)))
    }

    pub(super) fn reduce(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if name == "collect" && args.is_empty() && self.iterator_method(e, "collect")
            && let Some(value) = self.owned_zip_map_collect(e, recv)?
        {
            return Ok(value);
        }
        if let ("find", [predicate]) = (name, args)
            && self.iterator_method(e, "find")
            && let Some(value) = self.range_from_find(recv, predicate)?
        {
            return Ok(value);
        }
        if name == "sum" && args.is_empty() && !self.successors.is_empty()
            && self.iterator_method(e, "sum")
            && let Some(value) = self.successor_sum(e, recv)?
        {
            return Ok(value);
        }
        if args.is_empty() && let Some(value) = self.once_chain_reduction(e, recv, name) {
            return value;
        }
        if let ("fold", [seed, callback]) = (name, args)
            && let Some(result) = self.mapped_tuple_fold(e, recv, seed, callback, None)?
        {
            return Ok(result);
        }
        if let ("cmp", [right]) = (name, args)
            && self.iterator_method(e, "cmp")
            && let Some(value) = self.utf16_comparison(e, recv, right)?
        {
            return Ok(value);
        }
        if let ("rfind", [predicate]) = (name, args)
            && self.program.types.integer_range(self.check.expr_ty(recv))
        {
            return self.reverse_find(e, recv, predicate);
        }
        if let Some(value) = self.chars_snapshot_terminal(recv, name, args)? {
            return Ok(value);
        }
        if let Some(value) = self.slice_terminal(e, recv, name, args)? {
            return Ok(value);
        }
        if let Some(value) = self.enumerate_slice_terminal(recv, name, args)? {
            return Ok(value);
        }
        if let ("for_each", [callback]) = (name, args)
            && self.iterator_method(e, "for_each")
        {
            let default_terminal = self.check.type_dependent_def_id(e.hir_id).is_some_and(|method| {
                let Some(owner) = self.tcx.trait_of_assoc(method) else { return false };
                let receiver_ty = self.check.expr_ty(recv);
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                ["for_each", "fold", "try_fold"].iter().all(|needed| {
                    self.tcx
                        .associated_items(owner)
                        .in_definition_order()
                        .find(|item| item.name().as_str() == *needed)
                        .is_some_and(|item| {
                            !traits::iterator_method_overridden(self.tcx, env, item.def_id, receiver_ty)
                        })
                })
            });
            if default_terminal {
                match self.mutable_projected_for_each(recv, callback) {
                    Ok(Some(value)) => return Ok(value),
                    Ok(None) => {}
                    Err(error) => return Err(error),
                }
            }
            if let Some(value) = self.mutable_slice_for_each(recv, callback)? {
                return Ok(value);
            }
        }
        if let Some(value) = self.integer_range_terminal(recv, name, args)? {
            return Ok(value);
        }
        // A local opaque iterator hides one concrete state type. For a direct
        // `next`, resolve the Iterator method against that revealed type and
        // use the external MIR interpreter before trying to materialize the
        // opaque value as a collection pipeline. This is ordinary rustc trait
        // resolution; adapters inside the state machine still lower only when
        // their exact standard state transitions are representable.
        if name == "next"
            && args.is_empty()
            && let Some(method) = self.check.type_dependent_def_id(e.hir_id)
        {
            if self.iterator_method(e, "next")
                && let Some((reader, owner)) = self.generic_io_bytes(recv)
            {
                let object = self.io_bytes_place(reader, owner)?;
                return self.io_bytes_next_code(&object, owner, e);
            }
            let raw_receiver_ty = self.check.expr_ty(recv);
            let iterator_ty = crate::types::reveal_local_iterators_deep(self.tcx, raw_receiver_ty, 0);
            let standard_adaptor = crate::types::std_iter_adaptor(self.tcx, iterator_ty).is_some();
            if (iterator_ty != raw_receiver_ty || standard_adaptor)
                && !matches!(iterator_ty.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..))
            {
                let next_args = self.tcx.mk_args(&[iterator_ty.into()]);
                let (target, types) = self.resolved(method, next_args);
                if target != method
                    && !target.is_local()
                    && let Ok(Some(code)) = self.external_mir_mut_call(target, types, e, &[recv])
                {
                    return Ok(code);
                }
            }
        }
        if let Some(value) = self.owned_vec_rfold(e, recv, name, args)? {
            return Ok(value);
        }
        if let Some(value) = self.wide_inclusive_range_product(e, recv, name, args)? {
            return Ok(value);
        }
        // `Rev::nth` is exactly the inner iterator's `nth_back` in std. When
        // the reversed receiver is just a mutable reborrow of a generic
        // iterator place, dispatch that operation directly instead of trying
        // to materialize the temporary Rev adapter.
        if name == "nth"
            && let [count] = args
            && let E::MethodCall(_, reborrow, [], _) = recv.kind
            && self.iterator_method(recv, "rev")
            && self.iterator_method(e, "nth")
            && self
                .check
                .expr_ty(recv)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| {
                    self.tcx.crate_name(def.did().krate).as_str() == "core"
                        && matches!(
                            self.tcx.def_path_str(def.did()).as_str(),
                            "core::iter::Rev" | "std::iter::Rev"
                        )
                })
            && let E::AddrOf(_, hir::Mutability::Mut, place) = reborrow.kind
            && matches!(place.kind, E::Path(_))
        {
            let place_ty = self.check.expr_ty(place);
            if matches!(place_ty.kind(), ty::Param(_) | ty::Alias(..))
                && let Some(rev) = self.check.type_dependent_def_id(recv.hir_id)
                && let Some(owner) = crate::types::reverse_iterator_trait(self.tcx, rev)
                && let Some(nth_back) = self
                    .tcx
                    .associated_items(owner)
                    .in_definition_order()
                    .find(|item| item.name().as_str() == "nth_back")
            {
                self.operations.push(Operation {
                    owner,
                    method: nth_back.def_id,
                    name: "nth_back".into(),
                    declaration: "fn nth_back(mut arg0: Self, move arg1: u64) -> Option<Self_Item>"
                        .into(),
                    result: "Option<Self_Item>".into(),
                    arg_count: 2,
                    fallible: false,
                    error_value: false,
                    constant: false,
                    projection: None,
                    method_types: Vec::new(),
                    nested_witness: None,
                    witness: None,
                    byte_buffer_args: Vec::new(),
                });
                self.propagated_refs
                    .borrow_mut()
                    .push(ty::TraitRef::new(self.tcx, owner, [place_ty]));
                let place = self.expr(place)?;
                let count = self.expr(count)?;
                let owner_name = crate::types::trait_name(self.tcx, owner);
                return Ok(format!(
                    "{owner_name}.nth_back(mut {place}, move {count})"
                ));
            }
        }
        if let ("fold" | "rfold", [init, callback]) = (name, args)
            && let Some(value) = self.fused_fold(e, recv, init, callback)?
        {
            return Ok(value);
        }
        if let ("fold", [init, callback]) = (name, args)
            && self.key.args.is_some()
            && self.iterator_method(e, "fold")
            && matches!(init.kind, E::Tup([]))
            && let Some(value) = self.default_tuple_fold(e, recv, callback)?
        {
            return Ok(value);
        }
        let n = e.hir_id.local_id.as_u32();
        let binder = self.unique_local(format!("baItem{n}"));
        let acc = self.unique_local(format!("baAcc{n}"));
        let mut item = binder.clone();
        let mut steps = Vec::new();
        let mut setup = Vec::new();
        if let ("collect", []) = (name, args)
            && self
                .check
                .expr_ty(e)
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            && let E::MethodCall(_, outer, [], _) = recv.kind
            && self.iterator_method(recv, "flatten")
        {
            // Collect consumes the whole flatten iterator. For rows that are
            // vectors of char, walking each row before the next outer row is
            // exactly the flatten order, and String::from_iter<char> appends
            // each Unicode scalar. Borrowed rows are immutable snapshots in
            // the pipeline representation, so copying their scalar elements
            // does not observe the erased reference.
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let row = recv_item(self.tcx, env, self.check.expr_ty(outer))
                .ok_or("flatten row")?;
            let row = row.peel_refs();
            let ty::Adt(row_def, row_args) = row.kind() else {
                return Err("flatten row type".into());
            };
            if !self.tcx.is_diagnostic_item(sym::Vec, row_def.did())
                || !self.program.types.global_allocator(row_args)
                || !matches!(row_args.type_at(0).kind(), ty::Char)
            {
                return Err("flatten row item".into());
            }
            let (source, _) = self.pipeline(outer, true, &mut setup, &mut steps, &mut item)?;
            self.seal_positions(&source, &mut steps);
            let row_name = self.unique_local(format!("baFlattenRow{n}"));
            let index = self.unique_local(format!("baFlattenAt{n}"));
            let acc = self.unique_local(format!("baFlatString{n}"));
            steps.push(format!("let {row_name}: Vec<u32> = ({item}).clone()"));
            steps.push(format!(
                "for {index} in 0..{row_name}.len() {{ std.text.push_scalar(mut {acc}, {row_name}[{index}]) }}"
            ));
            setup.push(format!("let {acc}: str = \"\""));
            setup.push(format!("for {binder} in {source} {}", block(&steps)));
            setup.push(acc);
            return Ok(block(&setup));
        }
        if let ("collect", []) = (name, args)
            && self
                .check
                .expr_ty(e)
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
        {
            // Collecting a mapped slice::chunk_by consumes every row. Emit
            // the same lazy scan: the predicate for the following row is
            // evaluated only after the mapper for the preceding row. Rows
            // remain shared subslices of the source, so borrowed elements
            // are not detached and no clone implementation is observed.
            if let E::MethodCall(_, chunked, [mapper], _) = recv.kind
                && self.iterator_method(recv, "map")
                && let E::MethodCall(_, slice, [predicate], _) = chunked.kind
                && self
                    .check
                    .type_dependent_def_id(chunked.hir_id)
                    .is_some_and(|id| self.inherent_slice_method(id, &["chunk_by"]))
            {
                let source_ty = self.check.expr_ty(slice).peel_refs();
                let element = match source_ty.kind() {
                    ty::Slice(element) | ty::Array(element, _) => Some(*element),
                    ty::Adt(def, args)
                        if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                            && self.program.types.global_allocator(args) =>
                    {
                        Some(args.type_at(0))
                    }
                    _ => None,
                }
                .ok_or("chunk_by source")?;
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if wide_int(element)
                    || !self.tcx.type_is_copy_modulo_regions(env, element)
                    || !self.plain_copy_data(element)
                {
                    return Err("chunk_by element".into());
                }
                let generic = matches!(element.kind(), ty::Param(_) | ty::Alias(..));
                let witness = generic.then(|| self.copy_witness(element)).transpose()?;
                if generic {
                    // The predicate receives references in Rust, while Blood passes
                    // erased values. That bitwise copy is exact only when no
                    // interior mutability can be reached through the value.
                    let freeze = self.tcx.lang_items().freeze_trait().ok_or("Freeze trait")?;
                    self.propagated_refs
                        .borrow_mut()
                        .push(ty::TraitRef::new(self.tcx, freeze, [element]));
                }
                let element_blood = self.ty(element)?;
                let result_blood = self.ty(self.check.expr_ty(e))?;
                let source_blood = self.ty(source_ty)?;
                let mut source_name = self.unique_local(format!("baChunkBySource{n}"));
                let row = self.unique_local(format!("baChunkByRow{n}"));
                let mapped = self.unique_local(format!("baChunkByMapped{n}"));
                let position = self.unique_local(format!("baChunkByPos{n}"));
                let start = self.unique_local(format!("baChunkByStart{n}"));
                let end = self.unique_local(format!("baChunkByEnd{n}"));
                let left = self.unique_local(format!("baChunkByLeft{n}"));
                let right = self.unique_local(format!("baChunkByRight{n}"));
                let decision = self.unique_local(format!("baChunkByDecision{n}"));
                let source_expression = self.expr(slice)?;
                let place = crate::program::strip_trivial_hir(slice);
                if crate::program::local_path_binding(&self.check, place).is_some()
                    && !self.reads_rebindable_ref(place)
                {
                    // A callback may rebind a slice variable. Only reuse a
                    // stable place so every row comes from the original slice.
                    source_name = source_expression;
                } else {
                    setup.push(format!("let {source_name}: {source_blood} = {source_expression}"));
                }
                setup.push(format!("let {acc}: {result_blood} = []"));
                setup.push(format!("let {position}: u64 = 0"));
                let read = |index: String| {
                    let read = format!("{source_name}[{index}]");
                    if let Some(witness) = &witness {
                        format!("{witness}.copy_value({read})")
                    } else {
                        read
                    }
                };
                let predicate_value = self.iterator_callback(
                    predicate,
                    &[&left, &right],
                    &mut setup,
                )?;
                let mapped_value = self.iterator_callback(mapper, &[&row], &mut setup)?;
                let scan = block(&[
                    format!("let {start}: u64 = {position}"),
                    format!("let {end}: u64 = {start} + 1"),
                    format!(
                        "while {end} < {source_name}.len() {}",
                        block(&[
                            format!(
                                "let {left}: {element_blood} = {}",
                                read(format!("{end} - 1"))
                            ),
                            format!("let {right}: {element_blood} = {}", read(end.clone())),
                            format!("let {decision}: bool = {predicate_value}"),
                            format!("if {decision} {{ {end} += 1 }} else {{ break }}"),
                        ])
                    ),
                    format!("let {row}: [{element_blood}] = {source_name}[{start}..{end}]"),
                    format!("let {mapped} = {mapped_value}"),
                    format!("{acc}.push({mapped})"),
                    format!("{position} = {end}"),
                ]);
                setup.push(format!("while {position} < {source_name}.len() {scan}"));
                setup.push(acc);
                return Ok(block(&setup));
            }
            // Only the actual Some constructor is effect-free. A general
            // mapper can inspect captures, mutate state, or panic.
            let (source, wrap_some) = if let E::MethodCall(_, input, [mapper], _) = recv.kind
                && self.iterator_method(recv, "map")
                && let E::Path(ref path) = mapper.kind
                && let Res::Def(hir::def::DefKind::Ctor(..), ctor) =
                    self.check.qpath_res(path, mapper.hir_id)
                && self.tcx.is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
            {
                (input, true)
            } else {
                (recv, false)
            };
            if !wrap_some
                && let Ok(Some(result)) = self.machine_zip_collect(e, recv)
            {
                return Ok(result);
            }
            if !wrap_some
                && let Ok(Some(result)) = self.machine_collect(e, recv)
            {
                return Ok(result);
            }
            if let Some(result) = self.collect_scalar_drain(source, wrap_some)? {
                return Ok(result);
            }
            // Consume an owned Vec once. A shared iteration would leave
            // non-Copy payloads borrowed from the original allocation.
            if wrap_some
                && let E::MethodCall(_, vector, [], _) = source.kind
                && let Some(id) = self.check.type_dependent_def_id(source.hir_id)
                && self.tcx.is_lang_item(id, crate::LangItem::IntoIterIntoIter)
                && let vector_ty = self.check.expr_ty(vector)
                && vector_ty == self.check.expr_ty_adjusted(vector)
                && let ty::Adt(def, args) = vector_ty.kind()
                && self.tcx.is_diagnostic_item(sym::Vec, def.did())
                && self.owned_vector_element(args.type_at(0))
            {
                let input = self.unique_local(format!("baInput{n}"));
                let ty = self.ty(vector_ty)?;
                let result = self.ty(self.check.expr_ty(e))?;
                let element = self.ty(args.type_at(0))?;
                return Ok(block(&[
                    format!("let {input}: {ty} = {}", self.value(vector)?),
                    format!("let {acc}: {result} = []"),
                    format!(
                        "for {binder} in move {input} {{ {acc}.push(Option<{element}>.Some({binder})) }}"
                    ),
                    acc,
                ]));
            }
            if let Some(pending) = self.full_vec_drain(recv, &mut setup)? {
                setup.push(format!("{pending}.reverse()"));
                setup.push(pending);
                return Ok(block(&setup));
            }
            if let E::MethodCall(_, outer, [f], _) = recv.kind
                && self.iterator_method(recv, "flat_map")
                && let Some(element) = self.vec_callback_element(f)
                && let ty::Adt(_, out_args) = self.check.expr_ty(e).kind()
            {
                // Collect consumes the whole flattened iterator, so an owned
                // Vec produced by the callback can be indexed eagerly inside
                // its outer iteration without changing lazy/early-exit behavior.
                let target = out_args.type_at(0);
                let erased = |ty| self.tcx.erase_and_anonymize_regions(ty);
                let borrowed = element.walk().any(|arg| {
                    arg.as_region().is_some()
                        || arg.as_type().is_some_and(|ty| ty.is_ref())
                });
                if erased(element) != erased(target)
                    || element.has_non_region_param()
                    || borrowed
                    || !self.plain_copy_data(element)
                {
                    return Err("flat_map item".into());
                }
                let (source, _) = self.pipeline(outer, true, &mut setup, &mut steps, &mut item)?;
                self.seal_positions(&source, &mut steps);
                let element_blood = self.ty(element)?;
                let result_blood = self.ty(self.check.expr_ty(e))?;
                let inner_vec = self.unique_local(format!("baFlatMapVec{n}"));
                let inner_index = self.unique_local(format!("baFlatMapAt{n}"));
                let inner_item = self.unique_local(format!("baFlatMapItem{n}"));
                let produced = self.iterator_callback(f, &[&item], &mut setup)?;
                steps.push(format!("let {inner_vec}: Vec<{element_blood}> = {produced}"));
                steps.push(format!(
                    "for {inner_index} in 0..{inner_vec}.len() {}",
                    block(&[
                        format!("let {inner_item} = {inner_vec}[{inner_index}]"),
                        format!("{acc}.push(({inner_item}).clone())"),
                    ])
                ));
                setup.push(format!("let {acc}: {result_blood} = []"));
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
                setup.push(acc.clone());
                return Ok(block(&setup));
            }
        }
        // The core &mut I fold forwards through try_fold. On a local
        // iterator with both by_ref and try_fold inherited from Iterator,
        // the default consumes next() until the first None. Reborrow the
        // same iterator and callback, preserving their states across folds.
        if let ("fold", [init, callback]) = (name, args)
            && self.iterator_method(e, "fold")
            && let E::MethodCall(_, base, [], _) = recv.kind
            && self.iterator_method(recv, "by_ref")
            && let Some(by_ref) = self.check.type_dependent_def_id(recv.hir_id)
            && let Some(owner) = self.tcx.lang_items().iterator_trait()
            && let iterator = self.check.expr_ty(base)
            && iterator.ty_adt_def().is_some_and(|def| def.did().is_local())
            && matches!(self.check.expr_ty(recv).kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if *inner == iterator)
            && self.check.node_args(e.hir_id).type_at(0) == self.check.expr_ty(recv)
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, callee) = callback.kind
            && let ty::Param(param) = self.check.expr_ty(callee).kind()
            && self.program.functions[&self.key].callables.contains_key(&param.index)
            && self.expr_local(callee).is_some()
            && self.expr_local(base).is_some()
            && self.expr_local(init).is_some()
            && self.check.expr_ty(init) == self.check.expr_ty(e)
            && self.check.expr_adjustments(init).is_empty()
        {
            let tcx = self.tcx;
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let by_ref_site = self.check.node_args(recv.hir_id);
            if by_ref_site.type_at(0) != iterator
                || !ty::Instance::try_resolve(tcx, env, by_ref, by_ref_site)
                    .ok()
                    .flatten()
                    .is_some_and(|instance| instance.def_id() == by_ref)
                || traits::iterator_try_fold_overridden(tcx, env, owner, iterator)
            {
                return Err("borrowed iterator override".into());
            }
            let next = tcx.lang_items().get(crate::LangItem::IteratorNext)
                .ok_or("missing iterator next")?;
            let (target, types) = self.resolved(next, tcx.mk_args(&[iterator.into()]));
            if !target.is_local() || track_caller(tcx, target) {
                return Err("borrowed iterator next".into());
            }
            let key = self.call_key(target, types)?;
            let next = self.invoke_instantiated(key, &[base], None, Some(types), None, None)?;
            let initial = self.value(init)?;
            let output = self.ty(self.check.expr_ty(e))?;
            let update = self.iterator_callback(callback, &[&acc, &binder], &mut setup)?;
            setup.push(format!("let {acc}: {output} = {initial}"));
            setup.push(format!("while {next} is .Some({binder}) {{ {acc} = {update} }}"));
            setup.push(acc);
            return Ok(block(&setup));
        }
        if let ("for_each", [callback]) = (name, args)
            && self.iterator_method(e, "for_each")
            && let E::MethodCall(_, left, [right], _) = recv.kind
            && self.iterator_method(recv, "zip")
            && (crate::types::shared_slice(self.check.expr_ty(right))
                || self.program.types.vec_element(self.check.expr_ty(right)).is_some()
                || matches!(right.kind, E::MethodCall(_, _, [], _)
                    if self.check.type_dependent_def_id(right.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))))
            && let E::MethodCall(_, target, [], _) = left.kind
            && (matches!(self.check.expr_ty(target).peel_refs().kind(), ty::Slice(_) | ty::Array(..))
                || self.deref_vec_field(self.check.expr_ty(target).peel_refs(), true).is_some())
            && crate::types::mutable_slice(self.check.expr_ty_adjusted(target))
            && self.check.type_dependent_def_id(left.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
        {
            return self.mutable_zip_for_each(recv, target, right, callback);
        }
        if let ("for_each", [callback]) = (name, args)
            && self.iterator_method(e, "for_each")
            && matches!(recv.kind, E::Path(_))
            && let fused = self.fused_iterator(self.check.expr_ty(recv))
            && let ty::Param(param) = fused.unwrap_or(self.check.expr_ty(recv).peel_refs()).kind()
            && let Some(iterator) = self.tcx.lang_items().iterator_trait()
            && self.program.functions[&self.key]
                .traits
                .contains(&(iterator, param.index))
        {
            // The blanket &mut I fold forwards to I::try_fold. An owned
            // iterator can override for_each itself or its default fold.
            // Fuse keeps the default for_each and hands an unfinished inner
            // iterator to that iterator's own fold.
            let site_ty = fused.unwrap_or(self.check.node_args(e.hir_id).type_at(0));
            let required: &[&str] = match *site_ty.kind() {
                _ if fused.is_some() => &["fold"],
                ty::Ref(_, inner, hir::Mutability::Mut)
                    if inner == self.check.expr_ty(recv).peel_refs() => &["try_fold"],
                ty::Param(p) if p.index == param.index => &["for_each", "fold"],
                _ => return Err("unsupported for_each receiver".into()),
            };
            // An owned receiver reaches its own fold through the witness, so
            // only an override of for_each itself still has to be refused.
            let owned_item = (matches!(site_ty.kind(), ty::Param(_))
                && (fused.is_some() || site_ty == self.check.expr_ty(recv)))
                .then(|| recv_item(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id), site_ty))
                .flatten()
                .filter(|item| !item.is_ref());
            let routed = if let Some(item) = owned_item
                && let Some(state) = self.fold_state(callback)?
            {
                Some((item, self.ty(item)?, self.ty(site_ty)?, state))
            } else {
                None
            };
            if fused.is_some() && routed.is_none() {
                return Err("for_each on a fused iterator".into());
            }
            for name in required {
                if routed.is_some() && *name == "fold" {
                    continue;
                }
                let method = self.tcx.associated_items(iterator).in_definition_order()
                    .find(|item| item.name().as_str() == *name)
                    .ok_or("iterator reduction method")?;
                self.default_reductions.insert((method.def_id, param.index));
            }
            if let Some((item, item_text, iterator_text, state)) = routed {
                let place = self.direct_value(recv)?;
                let cursor = if fused.is_some() {
                    self.unique_local(format!("baFuseInner{n}"))
                } else {
                    place.clone()
                };
                let current = self.unique_local(format!("baForEachItem{n}"));
                let acc = self.unique_local(format!("baForEachState{n}"));
                let body = self.iterator_callback(callback, &[&current], &mut setup)?;
                // Blood cannot keep an item in a captured place. Hand the
                // places written by the callback through the accumulator and
                // give them back to their owners after the fold.
                let tuple = |parts: Vec<String>| match parts.as_slice() {
                    [one] => one.clone(),
                    _ => format!("({})", parts.join(", ")),
                };
                let names: Vec<_> = state.iter().map(|(name, _, _)| name.clone()).collect();
                let moved = tuple(names.iter().map(|name| format!("move {name}")).collect());
                let state_text = tuple(state.iter().map(|(_, text, _)| text.clone()).collect());
                let witness_args = self.tcx.mk_args(&[site_ty.into(), item.into()]);
                self.method_witnesses.push((rustc_span::Symbol::intern("BaIteratorFold"), witness_args));
                self.program.types.witness_declarations.borrow_mut()
                    .insert("BaIteratorFold".into(), FOLD_WITNESS.into());
                if fused.is_some() {
                    // The steps write straight to their owners here, so no
                    // closure has to carry them through an accumulator.
                    let replay = self.unique_local(format!("baFoldCursor{n}"));
                    let step = format!("BaIteratorFold.step<{iterator_text}>(mut {replay})");
                    setup.push(format!(
                        "match move {place}.iter {{ .None => {{}}, .Some({cursor}) => {} }}",
                        block(&[
                            format!("let {replay}: BaFoldCursor<{iterator_text}, {item_text}> = BaIteratorFold.begin<{iterator_text}>(move {cursor})"),
                            Self::opaque_loop(&step, &current, &[body]),
                        ]),
                    ));
                    return Ok(block(&setup));
                }
                let mut lines = Vec::new();
                match names.as_slice() {
                    [] => (),
                    [one] => lines.push(format!("let {one}: {state_text} = move {acc}")),
                    _ => lines.push(format!("let {} = move {acc}", tuple(names.clone()))),
                }
                lines.extend([body, moved.trim_start_matches("move ").to_owned()]);
                let fold = format!(
                    "baIteratorFold<{item_text}, {iterator_text}, {state_text}>(move {cursor}, move {}, {{ (move {acc}: {state_text}, move {current}: {item_text}) -> {state_text} => {} }})",
                    moved.trim_start_matches("move "), block(&lines),
                );
                if names.is_empty() {
                    setup.push(fold);
                } else {
                    setup.push(format!("let {acc}: {state_text} = {fold}"));
                    match names.as_slice() {
                        [one] => setup.push(format!("{one} = move {acc}")),
                        _ => setup.extend(names.iter().enumerate()
                            .map(|(index, name)| format!("{name} = move {acc}.{index}"))),
                    }
                }
                return Ok(block(&setup));
            }
            let Some(next) = self
                .tcx
                .associated_items(iterator)
                .in_definition_order()
                .find(|item| item.name().as_str() == "next")
                .map(|item| item.def_id)
            else {
                return Err("iterator next operation".into());
            };
            let self_ty = self.check.expr_ty(recv).peel_refs();
            let site = self.tcx.mk_args(&[self_ty.into()]);
            let next =
                self.call_operation_with_site(e, iterator, next, &[recv], false, Some(site))?;
            let payload = self.unique_local(format!("baForEachPayload{n}"));
            let current = self.unique_local(format!("baForEachItem{n}"));
            let body = self.iterator_callback(callback, &[&current], &mut setup)?;
            setup.push(format!(
                "loop {}",
                block(&[
                    format!(
                        "let {current} = match move {next} {{ .None => break, .Some({payload}) => {payload} }}"
                    ),
                    body,
                ])
            ));
            return Ok(block(&setup));
        }
        if let ("for_each", [callback]) = (name, args)
            && let Some((base, width, _)) = self.direct_mutable_array_chunks_parts(recv)
        {
            let Some((source_place, source_len, source_offset)) =
                self.mutable_array_chunk_owner(base)?
            else {
                return Err("mutable array chunks place".into());
            };
            let callback_expr = match callback.kind {
                E::Path(ref path)
                    if let Res::Local(path_key) = self.check.qpath_res(path, callback.hir_id)
                        && let Some(&local) = self.local_closures.get(&path_key) =>
                {
                    local
                }
                _ => callback,
            };
            let E::Closure(closure) = callback_expr.kind else {
                return Err("mutable array chunk callback".into());
            };
            let body = self.tcx.hir_body(closure.body);
            if body.params.len() != 1 {
                return Err("mutable array chunk callback".into());
            }
            let PatKind::Binding(_, key, _, None) = body.params[0].pat.kind else {
                return Err("mutable array chunk callback".into());
            };
            if !matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                return Err("mutable array chunk callback".into());
            }
            self.mutable_array_chunks.insert(
                key,
                crate::lower::MutableArrayChunk {
                    source: source_place.clone(),
                    width,
                    at: binder.clone(),
                    offset: source_offset,
                },
            );
            let lowered = self.iterator_callback(callback, &[&binder], &mut setup);
            self.mutable_array_chunks.remove(&key);
            steps.push(lowered?);
            let len = self.unique_local(format!("baMutChunksLen{n}"));
            setup.push(format!("let {len}: u64 = {source_len} / {width}"));
            setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let ("find", [predicate]) = (name, args)
            && let Some(value) = self.slice_cursor_find(e, recv, predicate)?
        {
            return Ok(value);
        }
        if let ("find", [predicate]) = (name, args)
            && let Some(value) = self.reborrowed_enumerate_find(e, recv, predicate)?
        {
            return Ok(value);
        }
        let before_args =
            matches!(name, "fold" | "rposition" | "nth" | "join") || self.captures_by_value(args);
        if name == "count" && let Some(code) = self.slot_writes(e, recv) {
            return code;
        }
        // Determine whether the terminal can consume a hash container
        // without the original visit order. The pipeline checks the rule
        // against the iterated types before using Blood's own key order.
        let out = self.check.expr_ty(e);
        // FromIterator<()> evaluates the entire mapped slice for its side
        // effects. No element or accumulator is materialized in Blood.
        if name == "collect" && out.is_unit() && self.iterator_method(e, "collect")
            && let E::MethodCall(_, iter, [callback], _) = recv.kind
            && self.iterator_method(recv, "map")
            // A local item can implement a different FromIterator for ().
            && recv_item(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id), self.check.expr_ty(recv))
                .is_some_and(|ty| ty.is_unit())
            && let E::MethodCall(_, _, [], _) = iter.kind
            && self.check.type_dependent_def_id(iter.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
            && let E::Closure(closure) = callback.kind
            && self.tcx.closure_captures(closure.def_id).iter().all(|c| c.is_by_ref())
        {
            let (source, _) = self.pipeline(iter, false, &mut setup, &mut steps, &mut item)?;
            self.seal_positions(&source, &mut steps);
            steps.push(self.iterator_callback(callback, &[&item], &mut setup)?);
            setup.push(format!("for {binder} in {source} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if name == "collect" && let Some(code) = self.adapted_collect(e, recv) {
            return code;
        }
        if name == "collect" && self.iterator_method(e, "collect")
            && let Some(keys) = self.filtered_key_collect(recv, out)?
        {
            return Ok(keys);
        }
        if name == "collect" && self.iterator_method(e, "collect")
            && let Some(keys) = self.collect_text_keys(recv, out)?
        {
            return Ok(keys);
        }
        if name == "collect" && self.iterator_method(e, "collect")
            && let ty::Adt(def, types) = out.kind()
            && self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
            && self.program.types.global_allocator(types)
            && let Some(items) = self.collect_option(recv, types.type_at(0))?
        {
            return Ok(items);
        }
        if name == "collect" && self.iterator_method(e, "collect")
            && let Some(element) = self.program.types.vec_element(out)
        {
            if let ty::Adt(_, params) = out.kind()
                && self.program.types.global_allocator(params)
                && self.check.expr_adjustments(recv).is_empty()
            {
                if let Some(rows) = self.collect_text_pairs(recv, element)? {
                    return Ok(rows);
                }
                if let Some(args) = self.collect_env_args(recv, element)? {
                    return Ok(args);
                }
            }
            // A returned vec::IntoIter is the vector of its remaining items.
            if self.program.types.vec_into_iter_item(self.check.expr_ty(recv)) == Some(element)
                && self.check.expr_adjustments(recv).is_empty()
                && match recv.kind {
                    E::MethodCall(..) => self.check.type_dependent_def_id(recv.hir_id),
                    E::Call(fun, _) => match *self.check.expr_ty(fun).kind() {
                        ty::FnDef(id, _) => Some(id),
                        _ => None,
                    },
                    _ => None,
                }.is_some_and(|id| id.is_local())
            {
                return self.expr(recv);
            }
            if let Some(items) = self.collect_option(recv, element)? {
                return Ok(items);
            }
            if let Some(items) = self.drain_limited_fuse(recv, element, None)? {
                return Ok(items);
            }
        }
        let hash_rule = match name {
            "collect" if self.program.types.hash_set(out) => 5,
            "count" => 1,
            "sum" | "product" if matches!(out.kind(), ty::Uint(_)) => 2,
            "min" | "max"
                if matches!(out.kind(), ty::Adt(_, args)
                    if matches!(args.type_at(0).peel_refs().kind(),
                        ty::Int(_) | ty::Uint(_) | ty::Char | ty::Bool)) =>
            {
                3
            }
            "any" | "all"
                if args.iter().all(|arg| self.pure_total_predicate(arg)) =>
            {
                4
            }
            _ => 0,
        };
        let hash_rule = if self.order_free_chain(recv) { hash_rule } else { 0 };
        self.hash_reduce = hash_rule;
        let mut opaque_loop = None;
        let mut before_poll = Vec::new();
        let result_collect = name == "collect" && result_parts(self.tcx, out).is_some();
        // Prove propagation before the pipeline consumes lazy iterator aliases.
        let result_try_operands = if result_collect {
            self.direct_result_try_operands(recv)?
        } else {
            Vec::new()
        };
        let previous_cr = self.closure_result_value;
        if result_collect {
            self.closure_result_value = true;
        }
        // Keep callable parameters on the trait dispatch path so custom
        // terminals receive the callback unchanged.
        let direct_opaque = if matches!(name, "collect" | "find" | "any" | "all")
            && self.iterator_method(e, name)
            && let Some((next, element)) = self.copied_chain(recv, false, &mut setup)?
        {
            if name == "collect" {
                // A local item can implement a different FromIterator conversion.
                if !matches!(out.kind(), ty::Adt(_, args)
                    if self.program.types.vec_element(out) == Some(element)
                        && self.program.types.global_allocator(args))
                {
                    return Err("chain collection".into());
                }
                self.owned_move_items.insert(recv.hir_id);
            }
            Ok(Some(next))
        } else if name == "try_for_each"
            && let Some((base, source)) = self.projected_reborrow(e, recv)
        {
            let state = self.direct_value(base)?;
            self.projected_iterator_poll(source, self.check.expr_ty(base), &state)
        } else if name == "try_fold"
            && self.iterator_method(e, "try_fold")
            && self.expr_local(recv).is_some()
            && crate::types::is_std_iter_fuse(self.tcx, self.check.expr_ty(recv))
            && let ty::Adt(_, types) = self.check.expr_ty(recv).kind()
            && let ty::Param(param) = types.type_at(0).kind()
            && let [_, callback] = args
            && matches!(callback.kind, E::Closure(_))
        {
            let owner = self.tcx.lang_items().iterator_trait().ok_or("iterator trait")?;
            let method = self.check.type_dependent_def_id(e.hir_id).ok_or("try_fold")?;
            let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("next")?;
            self.require_default_fuse(types.type_at(0))?;
            self.default_reductions.insert((method, param.index));
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [types.type_at(0)]));
            let witness = self.iterator_next_witness(owner, next);
            let place = self.direct_value(recv)?;
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let element = recv_item(self.tcx, env, types.type_at(0)).ok_or("Fuse item")?;
            let result = format!("Option<{}>", self.ty(element)?);
            let inner = self.unique_local(format!("baFuseInner{n}"));
            let poll = format!("{witness}.next(mut {{value}})");
            Ok(Some(self.fuse_poll(&place, &result, n, &inner, &poll)))
        } else if (matches!(name, "all" | "any" | "find" | "find_map" | "rfind" | "try_fold" | "try_rfold")
            || self.owned_fold_field(e))
            && let Some(id) = self.check.type_dependent_def_id(e.hir_id)
            && (!self.iterator_cursor_place(id, recv)
                || args.last().is_some_and(|arg| matches!(arg.kind, E::Closure(_))))
            && (self.enumerated_fold(e, recv).is_some()
                || self.resolved(id, self.check.node_args(e.hir_id)).0 == id)
        {
            if let Some((base, owner, inner)) = self.reverse_enumerated_cursor(id, recv) {
                self.poll_reverse_enumerated_cursor(base, inner, owner, id, &mut before_poll, &mut steps, &mut item)
            } else if name == "rfold" && let Some(inner) = self.enumerated_fold(e, recv) {
                let owner = self.tcx.trait_of_assoc(id).ok_or("DoubleEndedIterator")?;
                self.poll_reverse_enumerated_cursor(recv, inner, owner, id, &mut before_poll, &mut steps, &mut item)
            } else if let Some(inner) = self.enumerated_fold(e, recv) {
                self.poll_enumerated_cursor(recv, inner, id, &mut steps, &mut item)
            } else if name == "find_map"
                && self.iterator_cursor_place(id, recv)
                && let Some(inner) = self.enumerated_cursor(recv)
            {
                self.poll_enumerated_cursor(recv, inner, id, &mut steps, &mut item)
            } else {
                self.direct_opaque_iterator_pipeline(id, recv, &mut setup)
            }
        } else if matches!(name, "fold" | "rfold") {
            self.adapted_field_fold(e, recv, args, &mut setup, &mut steps, &mut item)
        } else if matches!(name, "max_by" | "min_by") {
            self.opaque_enumerate_pipeline(recv, &mut setup, &mut steps, &mut item)
        } else {
            Ok(None)
        };
        let pipelined = match direct_opaque {
            Ok(Some(loopinfo)) => {
                opaque_loop = Some(loopinfo);
                Ok(("baOpaque".into(), false))
            }
            Ok(None) if name == "rfind" => Err("rfind source".into()),
            Ok(None) if name == "rfold" => Err("iterator terminal rfold".into()),
            Ok(None) if name == "collect" => {
                match self.opaque_map_pipeline(recv, &mut setup, &mut steps, &mut item) {
                    Ok(Some(loopinfo)) => {
                        opaque_loop = Some(loopinfo);
                        Ok(("baOpaque".into(), false))
                    }
                    Ok(None) => self.pipeline(recv, before_args, &mut setup, &mut steps, &mut item),
                    Err(error) => Err(error),
                }
            }
            Ok(None) if matches!(name, "sum" | "product" | "count") => {
                match self.concrete_machine_pipeline(e, recv, &mut setup, &mut steps, &mut item) {
                    Ok(Some(loopinfo)) => {
                        opaque_loop = Some(loopinfo);
                        Ok(("baOpaque".into(), false))
                    }
                    Ok(None) => self.pipeline(recv, before_args, &mut setup, &mut steps, &mut item),
                    Err(error) => Err(error),
                }
            }
            Ok(None) => self.pipeline(recv, before_args, &mut setup, &mut steps, &mut item),
            Err(error) => Err(error),
        };
        self.closure_result_value = previous_cr;
        self.hash_reduce = 0;
        let (mut source, indexable) = pipelined?;
        self.seal_positions(&source, &mut steps);
        if let ("position" | "rposition", [f]) = (name, args) {
            if let E::Closure(closure) = f.kind {
                let body = self.tcx.hir_body(closure.body);
                let input = self.check.pat_ty(body.params[0].pat);
                if !self.plain_copy_data(input)
                    && !self.program.types.snapshot_ref(input)
                    && !self.option_discriminant(body, input)
                {
                    return Err("position item".into());
                }
            } else if !matches!(self.check.expr_ty(f).kind(), ty::FnDef(..))
                || (name == "rposition" && !steps.is_empty())
            {
                return Err("position predicate".into());
            }
            let index = self.unique_local(format!("baPosition{n}"));
            if name == "rposition" && indexable && steps.is_empty() {
                item = format!("{source}[{index}]");
            }
            let test = self.iterator_callback(f, &[&item], &mut setup)?;
            let found = format!("if {test} {{\n    {acc} = .Some({index})\n    break\n}}");
            setup.push(format!("let {acc}: Option<u64> = .None"));
            if name == "rposition" {
                if !indexable {
                    return Err("rposition source".into());
                }
                setup.push(format!("let {index}: u64 = {source}.len()"));
                steps.push(format!("{index} -= 1"));
                if item == binder {
                    steps.push(format!("let {binder} = {source}[{index}]"));
                }
                steps.push(found);
                setup.push(format!("while {index} > 0 {}", block(&steps)));
            } else {
                setup.push(format!("let {index}: u64 = 0"));
                steps.push(found);
                steps.push(format!("{index} += 1"));
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
            }
            setup.push(acc);
            return Ok(block(&setup));
        }
        if let ("for_each", [callback]) = (name, args) {
            steps.push(self.iterator_callback(callback, &[&item], &mut setup)?);
            setup.push(format!("for {binder} in {source} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let ("try_for_each", [f]) = (name, args)
            && self.iterator_method(e, "try_for_each")
        {
            let method = self.check.type_dependent_def_id(e.hir_id).ok_or("try_for_each")?;
            let owner = self.tcx.trait_of_assoc(method).ok_or("try_for_each owner")?;
            let receiver_ty = self.check.expr_ty(recv);
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let projected = opaque_loop.is_some() && self.projected_reborrow(e, recv).is_some();
            if !projected && (traits::iterator_method_overridden(self.tcx, env, method, receiver_ty)
                || traits::iterator_try_fold_overridden(self.tcx, env, owner, receiver_ty))
            {
                return Err("iterator try_for_each witness".into());
            }
            let output = self.check.expr_ty(e);
            let ty::Adt(def, output_args) = output.kind() else {
                return Err("try_for_each output".into());
            };
            let result_output = self.tcx.is_diagnostic_item(sym::Result, def.did());
            // Only the Result residual has a differentially proven channel
            // here. Option and ControlFlow have different residual storage
            // and stay TODO instead of sharing an unverified shape.
            if !result_output || output_args.is_empty() || !output_args.type_at(0).is_unit() {
                return Err("try_for_each output".into());
            }
            let step = self.unique_local(format!("baTryEachStep{n}"));
            let value = self.unique_local(format!("baTryEachValue{n}"));
            let failed = self.unique_local(format!("baTryEachFailed{n}"));
            let result = self.unique_local(format!("baTryEach{n}"));
            let mut captures = Vec::new();
            let previous_cr = self.closure_result_value;
            self.closure_result_value = result_output;
            let lowered = self.iterator_callback(f, &[&item], &mut captures);
            self.closure_result_value = previous_cr;
            let lowered = lowered?;
            let output_blood = self.ty(output)?;
            steps.push(format!("let {step}: {output_blood} = {lowered}"));
            let success = format!("Ok({value})");
            let residual = format!("Err({value})");
            let assign = format!("{result} = {output_blood}.Err({value})");
            steps.push(format!(
                "match move {step} {{ .{success} => {{}}, .{residual} => {{ {assign}; {failed} = true; break }} }}"
            ));
            let initial = format!("{output_blood}.Ok(())");
            setup.push(format!("let {result}: {output_blood} = {initial}"));
            setup.push(format!("let {failed}: bool = false"));
            setup.extend(captures);
            self.std_results.insert(e.hir_id);
            if let Some(next_call) = &opaque_loop {
                setup.push(Self::opaque_loop(next_call, &binder, &steps));
            } else {
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
            }
            setup.push(result);
            return Ok(block(&setup));
        }
        if let ("try_fold" | "try_rfold", [init, f]) = (name, args) {
            fn tail_contains<'a>(expr: &Expr<'a>, target: hir::HirId) -> bool {
                if expr.hir_id == target {
                    return true;
                }
                match expr.kind {
                    E::Block(body, _) => body.expr.is_some_and(|tail| tail_contains(tail, target)),
                    E::If(_, then, otherwise) => {
                        tail_contains(then, target)
                            || otherwise.is_some_and(|expr| tail_contains(expr, target))
                    }
                    E::Match(_, arms, _) => arms.iter().any(|arm| tail_contains(arm.body, target)),
                    E::DropTemps(inner) => tail_contains(inner, target),
                    E::Ret(Some(inner)) => tail_contains(inner, target),
                    _ => false,
                }
            }
            let output = self.check.expr_ty(e);
            let ty::Adt(def, output_args) = output.kind() else {
                return Err("try_fold output".into());
            };
            let option_output = self.tcx.is_lang_item(def.did(), crate::LangItem::Option);
            let result_output = self.tcx.is_diagnostic_item(sym::Result, def.did());
            let control_flow = def.is_enum() && def.variants().iter().any(|variant| {
                self.tcx.is_lang_item(variant.def_id, crate::LangItem::ControlFlowContinue)
            });
            if !option_output && (opaque_loop.is_none() || !(result_output || control_flow)) {
                return Err("try_fold output".into());
            }
            let acc_ty = output_args.type_at(0);
            if !option_output {
                // The loop accumulator can carry the early residual only when
                // both variants use the same value type.
                if output_args.len() != 2
                    || self.tcx.erase_and_anonymize_regions(acc_ty)
                        != self.tcx.erase_and_anonymize_regions(output_args.type_at(1))
                {
                    return Err("try_fold residual".into());
                }
            }
            let borrowed_acc = self.program.types.borrowed(acc_ty);
            let borrowed_snapshot = match acc_ty.kind() {
                ty::Ref(_, inner, hir::Mutability::Not) if borrowed_acc => {
                    self.program.types.snapshot_cloneable_data(*inner)
                }
                _ => false,
            };
            // A projected accumulator can move from step to step under
            // the same default-reduction obligation as the cursor. The
            // residual above has exactly the same type as the success.
            let owned_result = result_output && opaque_loop.is_some() && match acc_ty.kind() {
                ty::Param(_) => self.program.functions[&self.key].result_loan.is_some_and(|(_, site)| site == e.hir_id)
                    || crate::types::is_std_iter_fuse(self.tcx, self.check.expr_ty(recv)),
                ty::Alias(_, alias) => !borrowed_acc
                    && matches!(alias.kind, ty::AliasTyKind::Projection { .. })
                    && matches!(self.check.expr_ty_adjusted(recv).peel_refs().kind(), ty::Param(_)),
                _ => false,
            };
            if (!self.plain_copy_data(acc_ty) || borrowed_acc) && !borrowed_snapshot && !owned_result {
                return Err("try_fold accumulator".into());
            }
            let mut uses_try = false;
            let mut nested_try = false;
            if let E::Closure(closure) = f.kind {
                struct TryScan<'tcx> {
                    tcx: TyCtxt<'tcx>,
                    depth: usize,
                    direct: bool,
                    nested: bool,
                }
                impl<'v, 'tcx> Visitor<'v> for TryScan<'tcx> {
                    fn visit_expr(&mut self, expr: &'v hir::Expr<'v>) {
                        if matches!(expr.kind, E::Match(_, _, MatchSource::TryDesugar(_))) {
                            if self.depth == 0 {
                                self.direct = true;
                            } else {
                                self.nested = true;
                            }
                        }
                        if let E::Closure(closure) = expr.kind {
                            let body = self.tcx.hir_body(closure.body);
                            self.depth += 1;
                            self.visit_expr(body.value);
                            self.depth -= 1;
                            return;
                        }
                        hir::intravisit::walk_expr(self, expr);
                    }
                }
                let body = self.tcx.hir_body(closure.body);
                let mut scan = TryScan {
                    tcx: self.tcx,
                    depth: 0,
                    direct: false,
                    nested: false,
                };
                scan.visit_expr(body.value);
                uses_try = scan.direct;
                nested_try = scan.nested;
            }
            if uses_try && nested_try {
                return Err("nested closure ? in try_fold".into());
            }
            // A closure-local `?` can only become the caller's `return .None`
            // when the whole try_fold is the function result. On that path
            // closure None and function None are the same observable result.
            let body = self.tcx.hir_body_owned_by(self.id.expect_local());
            if uses_try && !option_output {
                return Err("try_fold result question mark".into());
            }
            if uses_try && !tail_contains(body.value, e.hir_id) {
                return Err("try_fold is not the function result".into());
            }
            let acc = self.unique_local(format!("baTryFold{n}"));
            let failed = self.unique_local(format!("baTryFoldFailed{n}"));
            let step = self.unique_local(format!("baTryFoldStep{n}"));
            let value = self.unique_local(format!("baTryFoldValue{n}"));
            let mut captures = Vec::new();
            let previous = self.tail_option_closure;
            self.tail_option_closure = uses_try;
            let previous_cr = self.closure_result_value;
            self.closure_result_value = result_output;
            let lowered = self.iterator_callback(f, &[&acc, &item], &mut captures);
            self.closure_result_value = previous_cr;
            self.tail_option_closure = previous;
            let lowered = lowered?;
            let acc_blood = self.ty(acc_ty)?;
            let output_blood = self.ty(output)?;
            steps.push(format!("let {step}: {output_blood} = {lowered}"));
            let (success, residual) = if control_flow {
                (format!("Continue {{ field0: {value} }}"), format!("Break {{ field0: {value} }}"))
            } else if result_output {
                (format!("Ok({value})"), format!("Err({value})"))
            } else {
                (format!("Some({value})"), "None".to_string())
            };
            let mut stop = Vec::new();
            if !option_output {
                stop.push(format!("{acc} = {value}"));
            }
            stop.push(format!("{failed} = true"));
            stop.push("break".into());
            let transfer = if owned_result { "move " } else { "" };
            steps.push(format!(
                "match {transfer}{step} {{ .{success} => {acc} = {value}, .{residual} => {} }}",
                block(&stop)
            ));
            let initial = self.expr(init)?;
            if borrowed_snapshot {
                // Shared accumulators are only navigation cursors in Rust. The
                // erased representation cannot store that loan across the loop,
                // so keep one deep snapshot of immutable, destructor-free data.
                // Later reference results are snapshots through the same
                // representation, and the final value is moved out once.
                setup.push(format!("let {acc}: {acc_blood} = ({initial}).clone()"));
            } else {
                setup.push(format!("let {acc}: {acc_blood} = {initial}"));
            }
            setup.push(format!("let {failed}: bool = false"));
            setup.extend(captures);
            if let Some(next_call) = &opaque_loop {
                setup.push(Self::opaque_loop(next_call, &binder, &steps));
            } else {
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
            }
            let final_line = if control_flow {
                format!("if {failed} {{ {output_blood}.Break {{ field0: {acc} }} }} else {{ {output_blood}.Continue {{ field0: {acc} }} }}")
            } else if result_output {
                // The loop constructs its own Result. A direct call to next
                // inside a specialization is not the enclosing fallible call.
                self.std_results.insert(e.hir_id);
                format!("if {failed} {{ {output_blood}.Err({acc}) }} else {{ {output_blood}.Ok({acc}) }}")
            } else {
                format!("if {failed} {{ {output_blood}.None }} else {{ {output_blood}.Some({acc}) }}")
            };
            setup.push(final_line);
            return Ok(block(&setup));
        }
        // Polling an opaque cursor yields an owned item. Only this path
        // can move a non-Copy search result out of the loop. Other sources
        // can bind the item through a view into the underlying collection.
        let found = self.check.expr_ty(e);
        let movable_owned = matches!(name, "find" | "find_map" | "rfind")
            && opaque_loop.is_some()
            && matches!(found.kind(), ty::Adt(def, args)
                if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                    && !self.program.types.borrowed(args.type_at(0))
                    && self.ty(args.type_at(0)).is_ok());
        let ty = self.ty(found)?;
        let mut acc_ty = ty.clone();
        let mut collect_wrap = None;
        let mut collect_heap = None;
        let mut collect_string_result = None;
        let mut collect_vec_result = None;
        let mut collect_vec_option = None;
        let mut captures = Vec::new();
        let bigint_terminal = crate::types::num_bigint_kind(self.tcx, self.check.expr_ty(e))
            .is_some_and(|kind| {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                recv_item(self.tcx, env, self.check.expr_ty(recv))
                    .and_then(|item| crate::types::num_bigint_kind(self.tcx, item))
                    == Some(kind)
            });
        let (init, update) = match (name, args) {
            ("sum", []) if bigint_terminal => {
                let out = self.check.expr_ty(e);
                let init = self.num_bigint_wrap(out, "std.bigint.BigInt.zero()".into())?;
                let acc_raw = self.num_bigint_unwrap(out, acc.clone());
                let item_raw = self.num_bigint_unwrap(out, item.clone());
                let step = self.num_bigint_wrap(
                    out,
                    format!("std.bigint.BigInt.add({acc_raw}, {item_raw})"),
                )?;
                (init, format!("{acc} = {step}"))
            }
            ("product", []) if bigint_terminal => {
                let out = self.check.expr_ty(e);
                let init = self.num_bigint_wrap(out, "std.bigint.BigInt.one()".into())?;
                let acc_raw = self.num_bigint_unwrap(out, acc.clone());
                let item_raw = self.num_bigint_unwrap(out, item.clone());
                let step = self.num_bigint_wrap(
                    out,
                    format!("std.bigint.BigInt.mul({acc_raw}, {item_raw})"),
                )?;
                (init, format!("{acc} = {step}"))
            }
            // Rust's floating-point Sum preserves -0.0 for empty iterators.
            ("sum", []) if self.check.expr_ty(e).is_floating_point() => {
                (format!("-0.0{ty}"), format!("{acc} += {item}"))
            }
            ("product", []) if self.check.expr_ty(e).is_floating_point() => {
                (format!("1.0{ty}"), format!("{acc} *= {item}"))
            }
            ("sum", []) => ("0".into(), format!("{acc} += {item}")),
            ("product", []) if wide_int(self.check.expr_ty(e)) => {
                if matches!(
                    self.check.expr_ty(recv).peel_refs().kind(),
                    ty::Adt(def, _)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                            || self.tcx.is_lang_item(def.did(), crate::LangItem::RangeInclusiveStruct)
                ) {
                    return Err("wide range iterator".into());
                }
                let out = self.check.expr_ty(e);
                ("(1u64, 0u64)".into(), self.wide_product_step(out, &acc, &item, n))
            }
            ("product", []) => ("1".into(), format!("{acc} *= {item}")),
            ("count", []) => ("0".into(), format!("{acc} += 1")),
            ("join", [separator]) => {
                let first = self.unique_local(format!("baJoinFirst{n}"));
                let sep = self.unique_local(format!("baJoinSep{n}"));
                let separator = self.expr(separator)?;
                setup.push(format!("let {sep}: str = {separator}"));
                setup.push(format!("let {first}: bool = true"));
                (
                    "\"\".clone()".into(),
                    format!(
                        "if {first} {{ {first} = false }} else {{ {acc}.push({sep}) }}\n{acc}.push({item})"
                    ),
                )
            }
            ("fold" | "rfold", [init, f]) => (
                self.expr(init)?,
                format!(
                    "{acc} = {}",
                    self.iterator_callback(f, &[&acc, &item], &mut captures)?
                ),
            ),
            ("any" | "all", [f]) => {
                let flag = name == "all";
                let test = self.iterator_callback(f, &[&item], &mut captures)?;
                (
                    flag.to_string(),
                    format!(
                        "if ({test}) == {} {{\n    {acc} = {}\n    break\n}}",
                        !flag, !flag
                    ),
                )
            }
            ("last", []) => {
                // The default consumes every item. For str::chars, walking
                // the immutable UTF-8 text forward also yields the final
                // scalar without any observable per-item effects.
                let id = self
                    .check
                    .type_dependent_def_id(e.hir_id)
                    .ok_or("iterator terminal last")?;
                let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
                let receiver = self.check.expr_ty(recv).peel_refs();
                let standard_default = target == id
                    && !receiver.has_param()
                    && receiver.ty_adt_def().is_some_and(|def| {
                        !def.did().is_local()
                            && matches!(self.tcx.crate_name(def.did().krate).as_str(), "core" | "alloc" | "std")
                    });
                if !standard_default && self.direct_chars_receiver(recv).is_none() {
                    return Err("iterator terminal last".into());
                }
                let ty::Adt(def, output_args) = self.check.expr_ty(e).kind() else {
                    return Err("iterator last output".into());
                };
                if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
                    return Err("iterator last output".into());
                }
                let payload = output_args.type_at(0);
                if !self.program.types.is_copy(payload) || self.program.types.borrowed(payload) {
                    return Err("iterator last item".into());
                }
                (
                    format!("{ty}.None"),
                    format!("{acc} = {ty}.Some({item})"),
                )
            }
            ("reduce", [f]) => {
                // The default implementation uses the first item as the
                // accumulator. Keep that optional accumulator in the same
                // order; Copy items make the two pattern copies exactly the
                // bitwise moves Rust performs.
                let id = self
                    .check
                    .type_dependent_def_id(e.hir_id)
                    .ok_or("iterator terminal reduce")?;
                let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
                if target != id
                    || matches!(
                        self.check.expr_ty(recv).peel_refs().kind(),
                        ty::Param(_) | ty::Alias(..)
                    )
                {
                    return Err("iterator terminal reduce".into());
                }
                let ty::Adt(def, output_args) = self.check.expr_ty(e).kind() else {
                    return Err("iterator reduce output".into());
                };
                if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
                    return Err("iterator reduce output".into());
                }
                let payload = output_args.type_at(0);
                if !self.program.types.is_copy(payload) || self.program.types.borrowed(payload) {
                    return Err("iterator reduce item".into());
                }
                let current = self.unique_local(format!("baReduceAcc{n}"));
                let step = self.iterator_callback(f, &[&current, &item], &mut captures)?;
                (
                    format!("{ty}.None"),
                    format!(
                        "{acc} = match {acc} {{ .Some({current}) => {ty}.Some({step}), .None => {ty}.Some({item}) }}"
                    ),
                )
            }
            ("min_by" | "max_by" | "min_by_key" | "max_by_key", [compare]) => {
                // This is the default std implementation, not an arbitrary
                // override selected by rustc for a concrete iterator.
                let id = self
                    .check
                    .type_dependent_def_id(e.hir_id)
                    .ok_or("iterator comparison terminal")?;
                let (target, _) = self.resolved(id, self.check.node_args(e.hir_id));
                if target != id
                    || matches!(
                        self.check.expr_ty(recv).peel_refs().kind(),
                        ty::Param(_) | ty::Alias(..)
                    )
                {
                    return Err(format!("iterator terminal {name}"));
                }
                if let ty::Adt(_, types) = self.check.expr_ty(e).kind() {
                    let payload = types.type_at(0).peel_refs();
                    let nested_vec = payload.walk().filter_map(|arg| arg.as_type()).any(|part| {
                        part.ty_adt_def().is_some_and(|def| {
                            self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                        })
                    });
                    // Enumerate over a slice yields (usize, &Vec<T>). The
                    // pipeline already owns a snapshot of the borrowed row.
                    if nested_vec {
                        let element = self.program.types
                            .enumerate_slice_iter_element(self.check.expr_ty(recv))
                            .and_then(|row| self.program.types.vec_element(row))
                            .ok_or("iterator comparison item")?;
                        if !name.ends_with("_key") || wide_int(element) {
                            return Err("iterator comparison item".into());
                        }
                        if matches!(element.kind(), ty::Param(_))
                            && self.storable.contains(&self.ty(element)?)
                            && self.tcx.type_is_copy_modulo_regions(
                                ty::TypingEnv::post_analysis(self.tcx, self.id), element)
                        {
                            self.copy_witness(element)?;
                        } else if !element.is_primitive() {
                            return Err("iterator comparison item".into());
                        }
                    }
                    if opaque_loop.is_none() && !self.plain_copy_data(payload) {
                        return Err("iterator comparison item".into());
                    }
                }
                let best = self.unique_local(format!("baBest{n}"));
                let mut pre_update = String::new();
                let mut none_arm = format!(".Some({item})");
                let replacement = if name.ends_with("_key") {
                    let key_ty = match *self.check.expr_ty(compare).kind() {
                        ty::Closure(_, parts) => parts.as_closure().sig().skip_binder().output(),
                        ty::FnDef(id, _)
                            if matches!(compare.kind, E::Path(_))
                                && (id.is_local()
                                    || self.program.types.imported_functions.contains(&id)) =>
                        {
                            normalized_signature(self.tcx, Key::original(id))?.output()
                        }
                        _ => return Err("iterator key callback".into()),
                    };
                    // Ordered references forward Ord to their referent. The
                    // representation stores that referent, so recursively
                    // prove the peeled key rather than rejecting the outer
                    // reference constructor.
                    let peeled_key = key_ty.peel_refs();
                    let primitive = peeled_key.is_integral() && !wide_int(peeled_key)
                        || peeled_key.is_bool()
                        || peeled_key.is_char();
                    let copy_param = matches!(peeled_key.kind(), ty::Param(_))
                        && self.plain_copy_data(peeled_key);
                    let tuple = matches!(key_ty.kind(), ty::Tuple(_))
                        && super::tuple_orderable(key_ty);
                    if !primitive && !copy_param && !tuple {
                        return Err("iterator key".into());
                    }
                    let best_key = self.unique_local(format!("baBestKey{n}"));
                    let item_key = self.unique_local(format!("baItemKey{n}"));
                    // std evaluates the key exactly once for every iterator
                    // item and then compares the cached keys. Repeating the
                    // callback for the current best would duplicate effects.
                    let item_keyed = self.iterator_callback(compare, &[&item], &mut captures)?;
                    captures.push(format!(
                        "let {best_key}: Option<{}> = .None",
                        self.ty(key_ty)?
                    ));
                    let cached_key = self.unique_local(format!("baCachedKey{n}"));
                    pre_update = format!(
                        "let {item_key} = {item_keyed}
let {cached_key} = match {best_key} {{ .Some({cached_key}) => {cached_key}, .None => {item_key} }}"
                    );
                    none_arm = format!(
                        "{{ {best_key} = .Some({item_key})
    .Some({item}) }}"
                    );
                    let cached = cached_key;
                    if name == "min_by_key" {
                        format!("if {item_key} < {cached} {{ {best_key} = .Some({item_key})
    .Some({item}) }} else {{ .Some({best}) }}")
                    } else {
                        format!("if {item_key} >= {cached} {{ {best_key} = .Some({item_key})
    .Some({item}) }} else {{ .Some({best}) }}")
                    }
                } else {
                    let ordering = self.unique_local(format!("baOrdering{n}"));
                    let compared = self.iterator_callback(compare, &[&best, &item], &mut captures)?;
                    let choose = if name == "min_by" {
                        format!("if {ordering} is .Greater {{ .Some({item}) }} else {{ .Some({best}) }}")
                    } else {
                        format!("if {ordering} is .Greater {{ .Some({best}) }} else {{ .Some({item}) }}")
                    };
                    format!("{{ let {ordering} = {compared}
    {choose} }}")
                };
                (
                    ".None".into(),
                    format!(
                        "{pre_update}
{acc} = match move {acc} {{ .Some({best}) => {replacement}, .None => {none_arm} }}"
                    ),
                )
            }
            ("min" | "max", [])
                if let ty::Adt(_, types) = self.check.expr_ty(e).kind()
                    && let element = types.type_at(0).peel_refs()
                    && element.is_integral()
                    && !wide_int(element) =>
            {
                let best = self.unique_local(format!("baBest{n}"));
                let op = if name == "min" { "<" } else { ">" };
                (
                    ".None".into(),
                    format!(
                        "{acc} = match {acc} {{ .Some({best}) => if {item} {op} {best} {{ .Some({item}) }} else {{ .Some({best}) }}, .None => .Some({item}) }}"
                    ),
                )
            }
            ("find_map", [f]) => {
                let text = matches!(found.kind(), ty::Adt(_, args)
                    if crate::types::shared_str(args.type_at(0)));
                if !text && !movable_owned
                    && (!self.plain_copy_data(found) || self.program.types.borrowed(found))
                {
                    return Err("find_map item".into());
                }
                // Test the stored option: invoking the mapper a second time
                // could repeat its effects or return a different value.
                let mapped = self.iterator_callback(f, &[&item], &mut captures)?;
                let update = if text {
                    // Copy the text before the iteration's bindings expire.
                    let candidate = self.unique_local(format!("baCandidate{n}"));
                    format!(
                        "let {candidate}: {ty} = {mapped}\nif {candidate}.is_some() {{\n    {acc} = {candidate}.clone()\n    break\n}}"
                    )
                } else {
                    format!("{acc} = {mapped}\nif {acc}.is_some() {{ break }}")
                };
                (".None".into(), update)
            }
            ("find" | "rfind", [f]) => {
                let snapshot = self.program.types.snapshot_output(found);
                if !snapshot
                    && (!self.plain_copy_data(found) || self.program.types.borrowed(found))
                    && !movable_owned
                {
                    return Err("find item".into());
                }
                let test = self.iterator_callback(f, &[&item], &mut captures)?;
                let value = if snapshot {
                    format!("({item}).clone()")
                } else {
                    item.clone()
                };
                (
                    ".None".into(),
                    format!("if {test} {{\n    {acc} = .Some({value})\n    break\n}}"),
                )
            }
            ("next", []) if matches!(recv.kind, E::MethodCall(..)) => {
                let found = self.check.expr_ty(e);
                if !self.check.expr_ty(recv).is_adt()
                    || !self.plain_copy_data(found)
                    || self.program.types.borrowed(found)
                {
                    return Err("next item".into());
                }
                (".None".into(), format!("{acc} = .Some({item})\nbreak"))
            }
            ("nth", [count]) => {
                let ty::Adt(def, types) = self.check.expr_ty(e).kind() else {
                    return Err("nth result".into());
                };
                if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
                    return Err("nth result".into());
                }
                let element = types.type_at(0);
                if !self.plain_copy_data(element) && !matches!(element.kind(), ty::Param(_)) {
                    return Err("nth item".into());
                }
                let remaining = self.unique_local(format!("baNth{n}"));
                captures.push(format!("let {remaining}: u64 = {}", self.expr(count)?));
                (
                    ".None".into(),
                    format!(
                        "if {remaining} > 0 {{\n    {remaining} -= 1\n    continue\n}}\n{acc} = .Some({item})\nbreak"
                    ),
                )
            }
            ("collect", []) => {
                let ty::Adt(def, args) = self.check.expr_ty(e).kind() else {
                    return Err("collect target".into());
                };
                let vec_result_element = match result_parts(self.tcx, out).map(|pair| pair.0).map(|ty| ty.kind()) {
                    Some(ty::Adt(vec_def, vec_args))
                        if self.tcx.is_diagnostic_item(sym::Vec, vec_def.did()) =>
                    {
                        Some(vec_args.type_at(0))
                    }
                    _ => None,
                };
                if let Some((collected, error_ty)) = result_parts(self.tcx, out)
                    && (matches!(collected.kind(), ty::Adt(string_def, _)
                        if self.tcx.is_lang_item(string_def.did(), crate::LangItem::String))
                        || vec_result_element.is_some())
                {
                    // Result::from_iter short-circuits on the first Err and
                    // does not consume later items. The tuple accumulator keeps
                    // the text and the first affine error apart until the end.
                    if self.program.types.borrowed(error_ty)
                        && !crate::types::shared_str(error_ty)
                    {
                        return Err("collect result error".into());
                    }
                    let id = self
                        .tcx
                        .get_diagnostic_item(sym::IteratorItem)
                        .ok_or("iterator item")?;
                    let projection = Ty::new_projection(
                        self.tcx,
                        ty::IsRigid::No,
                        id,
                        [self.check.expr_ty(recv)],
                    );
                    let element = self
                        .tcx
                        .try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                            ty::Unnormalized::new_wip(projection),
                        )
                        .map_err(|_| "unresolved result iterator item")?;
                    let Some((piece, item_error)) = result_parts(self.tcx, element) else {
                        return Err("collect result item".into());
                    };
                    if item_error != error_ty {
                        return Err("collect result item".into());
                    }
                    if !result_try_operands.is_empty() {
                        let outer = normalized_signature(self.tcx, self.key)?.output();
                        let outer_error = result_parts(self.tcx, outer).map(|pair| pair.1);
                        let erased_error = self.tcx.erase_and_anonymize_regions(error_ty);
                        let same_error = outer_error
                            .map(|ty| self.tcx.erase_and_anonymize_regions(ty))
                            == Some(erased_error);
                        let unchanged = result_try_operands.iter().all(|operand| {
                            operand.is_some_and(|operand| {
                                result_parts(self.tcx, self.check.expr_ty(operand))
                                    .map(|pair| self.tcx.erase_and_anonymize_regions(pair.1))
                                    == Some(erased_error)
                            })
                        });
                        if !same_error
                            || !unchanged
                            || self.type_contains_drop(self.check.expr_ty(recv))
                            || !self.directly_propagated_result(e.hir_id)
                        {
                            return Err("collect result closure propagation".into());
                        }
                    }
                    let error_blood = self.ty(error_ty)?;
                    let piece_name = self.unique_local(format!("baCollectPiece{n}"));
                    let error_name = self.unique_local(format!("baCollectError{n}"));
                    let failure = format!("{{{acc} = (({acc}.0).clone(), Option<{error_blood}>.Some({error_name}))\n    break\n}}");
                    if let Some(vec_element) = vec_result_element {
                        if vec_element != piece
                            || piece.walk().any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()))
                            || (!self.plain_copy_data(piece) && !self.program.types.cloneable_data(piece))
                            || self.handwritten_clone(piece)
                        {
                            return Err("collect result item".into());
                        }
                        let piece_blood = self.ty(piece)?;
                        acc_ty = format!("(Vec<{piece_blood}>, Option<{error_blood}>)");
                        collect_vec_result = Some((error_blood.clone(), piece_blood));
                        let push = if piece.is_numeric() || piece.is_bool() || piece.is_char() {
                            format!("{acc}.0.push({piece_name})")
                        } else {
                            format!("{acc}.0.push(move {piece_name})")
                        };
                        (
                            format!("([], Option<{error_blood}>.None)"),
                            format!(
                                "match {item} {{ .Ok({piece_name}) => {push}, .Err({error_name}) => {failure} }}"
                            ),
                        )
                    } else {
                        if !piece.peel_refs().is_char() {
                            return Err("collect result item".into());
                        }
                        acc_ty = format!("(str, Option<{error_blood}>)");
                        collect_string_result = Some(error_blood.clone());
                        (
                            format!("(\"\", Option<{error_blood}>.None)"),
                            format!(
                                "match {item} {{ .Ok({piece_name}) => std.text.push_scalar(mut {acc}.0, {piece_name}), .Err({error_name}) => {failure} }}"
                            ),
                        )
                    }
                } else if let ty::Adt(option, option_args) = out.kind()
                    && self.tcx.is_lang_item(option.did(), crate::LangItem::Option)
                    && let ty::Adt(list, list_args) = option_args.type_at(0).kind()
                    && (self.tcx.is_diagnostic_item(sym::Vec, list.did())
                        || self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), list.did()))
                {
                    // Option::from_iter stops at the first None and drops
                    // what it gathered. Later items are never requested.
                    let piece = list_args.type_at(0);
                    let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                    let element = recv_item(self.tcx, env, self.check.expr_ty(recv))
                        .ok_or("collect option item")?;
                    if !matches!(element.kind(), ty::Adt(def, args)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                            && args.type_at(0) == piece)
                        || (scalar_default(piece).is_none()
                            && !matches!(piece.kind(), ty::Alias(_, alias)
                                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                                    if self.tcx.is_diagnostic_item(sym::IteratorItem, def_id))
                                && self.iterator_method(recv, "map")))
                        || !self.program.types.global_allocator(list_args)
                        || !result_try_operands.is_empty()
                    {
                        return Err("collect option item".into());
                    }
                    let mode = if scalar_default(piece).is_none() { "move " } else { "" };
                    let blood = self.ty(piece)?;
                    let name = self.unique_local(format!("baCollectPiece{n}"));
                    acc_ty = format!("(Vec<{blood}>, bool)");
                    collect_vec_option = Some(blood);
                    (
                        "([], true)".into(),
                        format!(
                            "match {mode}{item} {{ .Some({name}) => {acc}.0.push({mode}{name}), .None => {{{acc}.1 = false\n    break\n}} }}"
                        ),
                    )
                } else if self.tcx.is_lang_item(def.did(), crate::LangItem::String) {
                    // String also implements FromIterator for strings and
                    // string slices. Only char items are Unicode scalars.
                    let id = self
                        .tcx
                        .get_diagnostic_item(sym::IteratorItem)
                        .ok_or("iterator item")?;
                    let projection = Ty::new_projection(
                        self.tcx,
                        ty::IsRigid::No,
                        id,
                        [self.check.expr_ty(recv)],
                    );
                    let element = self
                        .tcx
                        .try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                            ty::Unnormalized::new_wip(projection),
                        )
                        .map_err(|_| "unresolved string iterator item")?;
                    // String concatenation is exact in blood because str
                    // is immutable data: pushing copies the bytes, which is
                    // precisely what FromIterator does for char, &str and
                    // String items. Other item types (numbers, &String
                    // references behind generics) stay TODO.
                    let item_ty = element.peel_refs();
                    let string_item = item_ty.is_str()
                        || matches!(item_ty.kind(), ty::Adt(def, _)
                            if self.tcx.is_lang_item(def.did(), crate::LangItem::String));
                    if item_ty.is_char() {
                        (
                            "\"\"".into(),
                            format!("std.text.push_scalar(mut {acc}, {item})"),
                        )
                    } else if string_item {
                        ("\"\"".into(), format!("{acc}.push({item})"))
                    } else {
                        return Err("non-char string iterator".into());
                    }
                } else if let Some((key, value, inner_ty, wrap)) = self.collect_tree_map_parts(out) {
                    acc_ty = inner_ty;
                    collect_wrap = wrap;
                    let id = self
                        .tcx
                        .get_diagnostic_item(sym::IteratorItem)
                        .ok_or("iterator item")?;
                    let projection = Ty::new_projection(
                        self.tcx,
                        ty::IsRigid::No,
                        id,
                        [self.check.expr_ty(recv)],
                    );
                    let element = self
                        .tcx
                        .try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                            ty::Unnormalized::new_wip(projection),
                        )
                        .map_err(|_| "unresolved map iterator item")?;
                    if !self.ordered_map_item(key, value, element) {
                        return Err("collect map item".into());
                    }
                    (
                        "[]".into(),
                        self.ordered_map_insert_step(key, value, &acc, &item, n)?,
                    )
                } else if self.structural_heap(out)
                    && let E::MethodCall(_, iter, [_], _) = recv.kind
                    && let E::MethodCall(_, table, [], _) = iter.kind
                    && self.program.types.hash_map(self.check.expr_ty(table))
                {
                    // BinaryHeap::from_iter first collects a Vec and then
                    // heapifies it. Pushing one item at a time gives a
                    // different pop order when priorities tie.
                    let element = args.type_at(0);
                    let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                    if !self.iterator_method(recv, "map")
                        || recv_item(self.tcx, env, self.check.expr_ty(recv)) != Some(element)
                        || self.program.types.borrowed(element)
                    {
                        return Err("collect heap item".into());
                    }
                    acc_ty = format!("Vec<{}>", self.ty(element)?);
                    collect_heap = Some(element);
                    ("[]".into(), format!("{acc}.push(move {item})"))
                } else if self.program.types.hash_map(out) {
                    // HashMap collection is a left-to-right sequence of
                    // insertions; duplicate keys keep the later value. Blood's
                    // Map insertion has the same replacement behavior and the
                    // final map does not expose hash iteration order here.
                    let id = self
                        .tcx
                        .get_diagnostic_item(sym::IteratorItem)
                        .ok_or("iterator item")?;
                    let projection = Ty::new_projection(
                        self.tcx,
                        ty::IsRigid::No,
                        id,
                        [self.check.expr_ty(recv)],
                    );
                    let element = self
                        .tcx
                        .try_normalize_erasing_regions(
                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                            ty::Unnormalized::new_wip(projection),
                        )
                        .map_err(|_| "unresolved hash map iterator item")?;
                    let key = args.type_at(0);
                    let value = args.type_at(1);
                    let erase = |part| self.tcx.erase_and_anonymize_regions(part);
                    let pair_matches = matches!(element.kind(), ty::Tuple(fields)
                        if fields.len() == 2
                            && erase(fields[0]) == erase(key)
                            && erase(fields[1]) == erase(value));
                    // The mapper has just produced an owned pair. Consume each
                    // field exactly once, including affine keys and vectors.
                    if pair_matches && self.generic_hash_pairs(recv, key, value)? {
                        ("Map.new()".into(), format!("{acc}.insert(move {item}.0, move {item}.1)"))
                    } else {
                        // Other sources need inert Copy data for both fields.
                        if !pair_matches
                            || !self.program.types.hash_key(key)
                            || !self.program.types.is_copy(key)
                            || !self.program.types.is_copy(value)
                            || !(self.program.types.snapshot_cloneable_data(key)
                                || matches!(key.kind(), ty::Ref(_, text, hir::Mutability::Not)
                                    if text.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String))))
                            || !self.program.types.snapshot_cloneable_data(value)
                        {
                            return Err("collect hash map item".into());
                        }
                        (
                            "Map.new()".into(),
                            format!("{acc}.insert(({item}.0).clone(), ({item}.1).clone())"),
                        )
                    }
                } else if self.program.types.hash_set(out) {
                    // A set collect is order-independent. Keys use the exact
                    // derived/primitive hash witnesses required by every other
                    // Blood hash container. Copy keys can be read directly;
                    // affine keys are admitted only when the pipeline yields a
                    // fresh owned value, since insertion consumes that value.
                    let element = args.type_at(0);
                    let refers = element
                        .walk()
                        .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()));
                    let mapper = match recv.kind {
                        E::MethodCall(_, _, [f], _) if self.iterator_method(recv, "map") => Some(f),
                        _ => None,
                    };
                    // Every non-reference output of a successful map is an
                    // owned value in Rust, however the callback constructed it.
                    let fresh = mapper.is_some();
                    let copied_owned = matches!(recv.kind, E::MethodCall(..))
                        && (self.iterator_method(recv, "copied")
                            || self.iterator_method(recv, "cloned"));
                    let owned = fresh || copied_owned || self.filter_map_output(recv);
                    let generic = matches!(element.kind(), ty::Param(_));
                    if generic && self.owned_move_items.contains(&recv.hir_id) {
                        self.require_hash_bounds(element)?;
                    } else if refers
                        || !self.program.types.hash_key(element)
                        || !(self.program.types.is_copy(element) || owned)
                    {
                        return Err("collect hash element".into());
                    }
                    let ignored = self.unique_local(format!("baSetInsert{n}"));
                    (
                        "Set.new()".into(),
                        format!("let {ignored} = {acc}.insert(move {item})"),
                    )
                } else if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    || self
                        .tcx
                        .is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                    || (def.is_box() && matches!(args.type_at(0).kind(), ty::Slice(_)))
                {
                    // Blood push copies scalars. Other elements must be plain
                    // data to clone, or values a closure has just built.
                    let element = if def.is_box() {
                        match args.type_at(0).kind() {
                            ty::Slice(element) => *element,
                            _ => return Err("collect element".into()),
                        }
                    } else {
                        args.type_at(0)
                    };
                    let scalar = element.is_numeric() || element.is_bool() || element.is_char();
                    let refers = element
                        .walk()
                        .any(|arg| arg.as_type().is_some_and(|ty| ty.is_ref()));
                    let mapper = match recv.kind {
                        E::MethodCall(_, _, [f], _) if self.iterator_method(recv, "map") => Some(f),
                        _ => None,
                    };
                    let named = mapper.is_some_and(|f| {
                        matches!(*self.check.expr_ty(f).kind(), ty::FnDef(id, _)
                            if id.is_local() || self.program.types.imported_functions.contains(&id))
                    });
                    let fresh = named || mapper.is_some_and(|f| {
                        matches!(f.kind, E::Closure(_))
                            || self.integer_text_item(f).is_some()
                            || self.into_callback_site(f).is_some()
                    });
                    // copied/cloned yield a fresh owned element before the
                    // collect. copied is effect-free by its Copy bound; the
                    // pipeline has already rejected a handwritten Clone.
                    let copied_owned = matches!(recv.kind, E::MethodCall(..))
                        && (self.iterator_method(recv, "copied")
                            || self.iterator_method(recv, "cloned"));
                    // Both baTrim and the copy conversions yield owned Blood
                    // strings, including when Rust returns a shared str.
                    let mapped_text = (named && crate::types::shared_str(element))
                        || matches!(mapper.and_then(|f| self.text_callback(f)),
                            Some(TextCallback::Trim | TextCallback::Copy));
                    // A slice iterator mapped one-to-one has a trusted exact
                    // length. Rust collects these rows with no spare capacity,
                    // which is observable after Vec::into_flattened.
                    if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(args)
                        && let ty::Array(lane, _) = element.kind()
                        && scalar_default(*lane).is_some()
                        && !wide_int(*lane)
                        && let Some(zero) = self.plain_default(element)
                        && mapper.is_some()
                        && let E::MethodCall(_, iter, _, _) = recv.kind
                        && let E::MethodCall(_, _, [], _) = iter.kind
                        && self.check.type_dependent_def_id(iter.hir_id)
                            .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
                        && opaque_loop.is_none()
                    {
                        // Chunk iterators loop over indices, so their exact
                        // length belongs to the cursor, not the Blood range.
                        let len = if let Some(cursor) = self.sealed_positions.get(&source) {
                            cursor.len.clone()
                        } else {
                            let input = self.unique_local(format!("baCollectInput{n}"));
                            setup.push(format!("let {input} = {source}"));
                            source = input;
                            format!("{source}.len()")
                        };
                        let row = self.ty(element)?;
                        let seed = self.unique_local(format!("baRows{n}"));
                        setup.push(format!("let {seed} = Vec.filled<{row}>({len}, {zero})"));
                        setup.push(format!("{seed}.clear()"));
                        (format!("move {seed}"), format!("{acc}.push(move {item})"))
                    } else if scalar {
                        ("[]".into(), format!("{acc}.push({item})"))
                    } else if mapped_text {
                        ("[]".into(), format!("{acc}.push(move {item})"))
                    } else if fresh && self.tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                        && matches!(element.kind(), ty::Ref(_, text, hir::Mutability::Not)
                            if text.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String)))
                    {
                        ("[]".into(), format!("{acc}.push(({item}).clone())"))
                    } else if refers && !self.immutable_reference_snapshot(element) {
                        return Err("collect element".into());
                    } else if fresh
                        || copied_owned
                        || self.filter_map_output(recv)
                        || self.owned_move_items.contains(&recv.hir_id)
                    {
                        ("[]".into(), format!("{acc}.push(move {item})"))
                    } else if element.has_non_region_param() {
                        return Err("collect element".into());
                    } else if self.plain_copy_data(element) {
                        ("[]".into(), format!("{acc}.push(({item}).clone())"))
                    } else {
                        return Err("collect element".into());
                    }
                } else {
                    return Err("collect target".into());
                }
            }
            _ => return Err(format!("iterator terminal {name}")),
        };
        steps.push(update);
        setup.push(format!("let {acc}: {acc_ty} = {init}"));
        setup.extend(captures);
        setup.extend(before_poll);
        let result = if let Some(element) = collect_heap {
            self.heap_from_items(e, element, &acc, &acc_ty)?
        } else if let Some((outer, field)) = collect_wrap {
            format!("{outer} {{ {field}: {acc} }}")
        } else if let Some(error_blood) = collect_string_result.as_ref() {
            format!(
                "match move {acc} {{ (baCollectText, .Some(baCollectFailure)) => std.Result<str, {error_blood}>.Err(baCollectFailure), (baCollectText, .None) => std.Result<str, {error_blood}>.Ok(baCollectText) }}"
            )
        } else if let Some((error_blood, piece_blood)) = collect_vec_result.as_ref() {
            format!(
                "match move {acc} {{ (baCollectValues, .Some(baCollectFailure)) => std.Result<Vec<{piece_blood}>, {error_blood}>.Err(baCollectFailure), (baCollectValues, .None) => std.Result<Vec<{piece_blood}>, {error_blood}>.Ok(baCollectValues) }}"
            )
        } else if let Some(piece) = collect_vec_option.as_ref() {
            format!(
                "match move {acc} {{ (baCollectValues, baCollectFull) => if baCollectFull {{ Option<Vec<{piece}>>.Some(baCollectValues) }} else {{ Option<Vec<{piece}>>.None }} }}"
            )
        } else {
            acc.clone()
        };
        if let Some(next_call) = opaque_loop {
            // Reduce-family terminals on a witness-polled generic iterator:
            // std is first-next + fold, and the fold reaches the inner
            // iterator's own fold through the adapter chain (Enumerate
            // overrides fold and forwards). A fused next loop here would
            // diverge for any inner type overriding fold, so route the
            // remainder through the BaIteratorFold witness: the first item is
            // peeled with one next poll exactly as reduce does, then the
            // pipeline steps run on the items that the fold passes on. The
            // param-typed and concrete state-machine pipelines reach this shape.
            let mut routed = false;
            if matches!(name, "min_by" | "max_by")
                && let E::MethodCall(_, base, [], _) = recv.kind
                && self.iterator_method(recv, "enumerate")
                && matches!(base.kind, E::Path(_))
                && matches!(self.check.expr_ty(base).kind(), ty::Param(_))
            {
                let iterator_ty = self.check.expr_ty(base);
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if let Some(element) = recv_item(self.tcx, env, iterator_ty)
                    && let Ok(cursor) = self.direct_value(base)
                {
                    // Compute every fallible piece before mutating any
                    // translation state: a rendering failure must leave the
                    // unrouted emission exactly as the base produces it.
                    let texts = (|| {
                        Some((
                            self.ty(element).ok()?,
                            self.ty(iterator_ty).ok()?,
                        ))
                    })();
                    if let Some((item_ty_text, iterator_ty_text)) = texts {
                        let witness_args = self.tcx.mk_args(&[
                            iterator_ty.into(),
                            element.into(),
                        ]);
                        // The fold witness requirement replaces the
                        // default-fold seed: the instantiation is valid for
                        // inner types that override fold precisely because
                        // the witness carries their own fold.
                        if let ty::Param(param) = iterator_ty.kind()
                            && let Some(owner) = self.tcx.lang_items().iterator_trait()
                            && let Some(fold_method) = self.tcx.associated_items(owner).in_definition_order()
                                .find(|method| method.name().as_str() == "fold")
                        {
                            self.default_reductions.remove(&(fold_method.def_id, param.index));
                        }
                        self.method_witnesses.push((rustc_span::Symbol::intern("BaIteratorFold"), witness_args));
                        self.program.types.witness_declarations.borrow_mut().insert(
                            "BaIteratorFold".into(),
                            FOLD_WITNESS.into(),
                        );
                        // std reduce returns early when the first next is None:
                        // its fold only starts after a successful peel, so an
                        // empty iterator never observes a fold call.
                        let replay = self.unique_local(format!("baFoldCursor{}", e.hir_id.local_id.as_u32()));
                        let mut peel_steps = steps.clone();
                        peel_steps.push(format!(
                            "let {replay}: BaFoldCursor<{iterator_ty_text}, {item_ty_text}> = BaIteratorFold.begin<{iterator_ty_text}>(move {cursor})"
                        ));
                        let step = format!("BaIteratorFold.step<{iterator_ty_text}>(mut {replay})");
                        peel_steps.push(Self::opaque_loop(&step, &binder, &steps));
                        let routed_shape = format!(
                            "match {next_call} {{ .Some({binder}) => {}, .None => {{}} }}",
                            block(&peel_steps),
                        );
                        setup.push(routed_shape);
                        setup.push(result.clone());
                        routed = true;
                    }
                }
            }
            if !routed && name == "fold"
                && let Some(code) = self.routed_fold(e, recv, &next_call, &binder, &steps)?
            {
                setup.push(code);
                setup.push(result.clone());
                routed = true;
            }
            if !routed {
                setup.extend([Self::opaque_loop(&next_call, &binder, &steps), result]);
            }
        } else {
            setup.extend([format!("for {binder} in {source} {}", block(&steps)), result]);
        }
        if collect_string_result.is_some() || collect_vec_result.is_some() {
            self.std_results.insert(e.hir_id);
        }
        Ok(block(&setup))
    }

    // An owned generic iterator can override fold. Run the pipeline steps on
    // the items that its own fold passes on.
    fn routed_fold(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        next_call: &str,
        binder: &str,
        steps: &[String],
    ) -> Result<Option<String>, String> {
        let Some(place) = next_call.trim_start_matches("move ")
            .strip_prefix("BaTrait_std_iter_Iterator.next(mut ")
            .and_then(|text| text.strip_suffix(')'))
            .filter(|text| text.chars().all(|c| c.is_alphanumeric() || matches!(c, '_' | '.')))
        else {
            return Ok(None);
        };
        let mut base = recv;
        while let E::MethodCall(_, inner, _, _) = base.kind {
            base = inner;
        }
        let mut iterator = self.check.expr_ty(base);
        let counted = crate::types::enumerate_cursor_inner(self.tcx, iterator);
        if let Some(inner) = counted {
            iterator = inner;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let (ty::Param(param), Some(item)) = (iterator.kind(), recv_item(self.tcx, env, iterator)) else {
            return Ok(None);
        };
        let mut body = steps.to_vec();
        let mut before = Vec::new();
        if counted.is_some() {
            let Some(owner) = place.strip_suffix(".iter") else { return Ok(None) };
            let count = self.unique_local(format!("baCount{}", e.hir_id.local_id.as_u32()));
            before.push(format!("let {count}: u64 = {owner}.count"));
            for step in &mut body {
                *step = step.replace(&format!("{owner}.count"), &count);
            }
        }
        let mentions = |step: &String| step.match_indices(place).any(|(at, _)| {
            let word = |c: char| c.is_alphanumeric() || c == '_';
            !step[..at].ends_with(word) && !step[at + place.len()..].starts_with(word)
        });
        if body.iter().any(mentions) {
            return Ok(None);
        }
        let (item_text, iterator_text) = (self.ty(item)?, self.ty(iterator)?);
        if let Some(owner) = self.tcx.lang_items().iterator_trait()
            && let Some(fold) = self.tcx.associated_items(owner).in_definition_order()
                .find(|method| method.name().as_str() == "fold")
        {
            self.default_reductions.remove(&(fold.def_id, param.index));
        }
        let witness = self.tcx.mk_args(&[iterator.into(), item.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern("BaIteratorFold"), witness));
        self.program.types.witness_declarations.borrow_mut().insert("BaIteratorFold".into(), FOLD_WITNESS.into());
        let cursor = self.unique_local(format!("baFoldCursor{}", e.hir_id.local_id.as_u32()));
        before.push(format!(
            "let {cursor}: BaFoldCursor<{iterator_text}, {item_text}> = BaIteratorFold.begin<{iterator_text}>(move {place})"
        ));
        let step = format!("BaIteratorFold.step<{iterator_text}>(mut {cursor})");
        before.push(Self::opaque_loop(&step, binder, &body));
        Ok(Some(before.join("\n")))
    }

    // The defaults of min_by and max_by take the first item with next and
    // reduce the others with the iterator's own fold. On a tie min_by keeps
    // the earlier item and max_by the later one.
    pub(super) fn reduced_extreme(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        name: &str,
    ) -> Result<Option<String>, String> {
        let ty = self.check.expr_ty(recv);
        let ty::Param(param) = ty.kind() else { return Ok(None) };
        let Some(owner) = self.tcx.lang_items().iterator_trait() else { return Ok(None) };
        if !self.iterator_method(e, name)
            || self.expr_local(recv).is_none()
            || !self.check.expr_adjustments(recv).is_empty()
            || !self.program.functions[&self.key].traits.contains(&(owner, param.index))
            || !matches!(self.check.expr_ty(callback).kind(), ty::Param(param)
                if self.program.functions[&self.key].callables.contains_key(&param.index))
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Some(item) = recv_item(self.tcx, env, ty).filter(|item| !item.is_ref()) else {
            return Ok(None);
        };
        let method = |name: &str| self.tcx.associated_items(owner).in_definition_order()
            .find(|method| method.name().as_str() == name)
            .map(|method| method.def_id)
            .ok_or("iterator reduction method");
        for name in [name, "reduce"] {
            self.default_reductions.insert((method(name)?, param.index));
        }
        let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext).ok_or("next")?;
        let witness = self.iterator_next_witness(owner, next);
        let (item_text, iterator_text) = (self.ty(item)?, self.ty(ty)?);
        let args = self.tcx.mk_args(&[ty.into(), item.into()]);
        self.method_witnesses.push((rustc_span::Symbol::intern("BaIteratorFold"), args));
        self.program.types.witness_declarations.borrow_mut().insert("BaIteratorFold".into(), FOLD_WITNESS.into());
        let n = e.hir_id.local_id.as_u32();
        let [source, first, best, cursor, item] = ["baSource", "baFirst", "baBest", "baFoldCursor", "baItem"]
            .map(|name| self.unique_local(format!("{name}{n}")));
        let mut setup = vec![format!("let {source}: {iterator_text} = move {}", self.direct_value(recv)?)];
        let compared = self.iterator_callback(callback, &[&best, &item], &mut setup)?;
        let step = format!("BaIteratorFold.step<{iterator_text}>(mut {cursor})");
        let (greater, other) = if name == "min_by" { ("true", "false") } else { ("false", "true") };
        let output = format!("Option<{item_text}>");
        let steps = vec![format!(
            "if (match {compared} {{ .Greater => {greater}, .Less => {other}, .Equal => {other} }}) {{ {best} = {item} }}"
        )];
        setup.push(format!(
            "let {first}: {output} = match {witness}.next(mut {source}) {{ .None => .None, .Some({best}) => {} }}",
            block(&[
                format!("let {cursor}: BaFoldCursor<{iterator_text}, {item_text}> = BaIteratorFold.begin<{iterator_text}>(move {source})"),
                Self::opaque_loop(&step, &item, &steps),
                format!(".Some({best})"),
            ]),
        ));
        setup.push(first);
        Ok(Some(block(&setup)))
    }

    fn fused_iterator(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let ty::Adt(_, args) = ty.kind() else { return None };
        crate::types::is_std_iter_fuse(self.tcx, ty).then(|| args.type_at(0))
    }

    // The locals that a callback writes. None when a write reaches storage
    // that cannot travel by value, such as a field or a borrowed place.
    fn fold_state(
        &mut self,
        callback: &'tcx Expr<'tcx>,
    ) -> Result<Option<FoldState<'tcx>>, String> {
        let E::Closure(closure) = callback.kind else { return Ok(None) };
        let mut state = Vec::new();
        for capture in self.tcx.closure_captures(closure.def_id) {
            let rustc_middle::hir::place::PlaceBase::Upvar(upvar) = capture.place.base else {
                return Ok(None);
            };
            let ty = self.check.instantiate(capture.place.base_ty);
            // A local closure keeps no state of its own.
            if self.local_closures.contains_key(&upvar.var_path.hir_id) {
                continue;
            }
            if matches!(ty.kind(), ty::Param(param)
                if self.program.functions[&self.key].callables.contains_key(&param.index))
                || matches!(capture.info.capture_kind, ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable))
            {
                continue;
            }
            let key = upvar.var_path.hir_id;
            let name = self.bindings.get(&key).cloned().unwrap_or_else(|| self.local_name(key));
            if !capture.place.projections.is_empty() || self.program.types.borrowed(ty) {
                return Ok(None);
            }
            state.push((name, self.ty(ty)?, ty));
        }
        Ok(Some(state))
    }

    fn sole_expr<'a>(mut e: &'a Expr<'tcx>) -> Option<&'a Expr<'tcx>> {
        loop {
            match e.kind {
                E::DropTemps(inner) | E::Use(inner, _) => e = inner,
                E::Block(block, _) => {
                    if block.stmts.is_empty() {
                        e = block.expr?;
                    } else if block.expr.is_none() && block.stmts.len() == 1 {
                        e = match block.stmts[0].kind {
                            StmtKind::Expr(inner) | StmtKind::Semi(inner) => inner,
                            _ => return None,
                        };
                    } else {
                        return None;
                    }
                }
                _ => return Some(e),
            }
        }
    }

    fn single_pattern_binding(pat: &Pat<'tcx>) -> Option<hir::HirId> {
        match pat.kind {
            PatKind::Binding(_, key, _, None) => Some(key),
            PatKind::Ref(inner, _, _) => Self::single_pattern_binding(inner),
            _ => None,
        }
    }

    // A validation loop over unique keys is order-independent when its only
    // action is `if total_pure_condition { return constant_value }`. Every
    // offending item yields the same value, no item is consumed or mutated,
    // and the pure condition has no order-dependent effects. The admitted
    // constant value is deliberately narrow: data construction only, with no
    // arithmetic, indexing or calls other than enum/struct constructors.
    fn order_free_validation_loop(
        &mut self,
        pat: &Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> bool {
        fn value_is_order_free(
            check: &ty::TypeckResults<'_>,
            item: hir::HirId,
            e: &Expr<'_>,
            depth: u32,
        ) -> bool {
            if depth > 24 {
                return false;
            }
            let scan = |inner: &Expr<'_>| value_is_order_free(check, item, inner, depth + 1);
            match e.kind {
                E::Lit(_) => true,
                E::Path(ref path) => !matches!(
                    check.qpath_res(path, e.hir_id),
                    Res::Local(id) if id == item
                ),
                E::Call(fun, args) => {
                    let constructor = matches!(
                        fun.kind,
                        E::Path(ref path)
                            if matches!(
                                check.qpath_res(path, fun.hir_id),
                                Res::Def(hir::def::DefKind::Ctor(..), _)
                            )
                    );
                    constructor && args.iter().all(|arg| scan(arg))
                }
                E::Struct(_, fields, hir::StructTailExpr::None) => {
                    fields.iter().all(|field| scan(field.expr))
                }
                E::Tup(parts) | E::Array(parts) => parts.iter().all(|part| scan(part)),
                E::Block(block, _) => {
                    block.stmts.is_empty() && block.expr.is_some_and(|inner| scan(inner))
                }
                E::DropTemps(inner) | E::Use(inner, _) => scan(inner),
                _ => false,
            }
        }
        let Some(item) = Self::single_pattern_binding(pat) else {
            return false;
        };
        let Some(body) = Self::sole_expr(body) else {
            return false;
        };
        let E::If(cond, then, None) = body.kind else {
            return false;
        };
        if !Self::pure_total_expr(self.tcx, &self.check, cond, 0) {
            return false;
        }
        let Some(then) = Self::sole_expr(then) else {
            return false;
        };
        let E::Ret(Some(value)) = then.kind else {
            return false;
        };
        value_is_order_free(&self.check, item, value, 0)
    }

    fn moves_pair_key(&self, callback: &'tcx Expr<'tcx>) -> bool {
        let E::Closure(closure) = callback.kind else {
            return false;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else {
            return false;
        };
        let PatKind::Tuple([key, ignored], _) = param.pat.kind else {
            return false;
        };
        let ty::Tuple(fields) = self.check.pat_ty(param.pat).kind() else {
            return false;
        };
        fields.len() == 2
            && matches!(key.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            && matches!(ignored.kind, PatKind::Wild)
            && self.closed_copy(fields[1])
            && self.check.expr_ty(body.value) == fields[0]
            && self.check.expr_ty_adjusted(body.value) == fields[0]
            && Self::map_key_binding(param.pat).is_some_and(|binding| {
                self.expr_local(body.value) == Some(binding)
            })
    }

    fn map_key_binding(pat: &Pat<'tcx>) -> Option<hir::HirId> {
        // Require the complete key. A tuple projection can collapse two
        // different keys and make the last write depend on iteration order.
        let PatKind::Tuple([key, _], dots) = pat.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some() {
            return None;
        }
        Self::single_pattern_binding(key)
    }

    pub(super) fn expr_local_through_refs(&self, e: &Expr<'tcx>) -> Option<hir::HirId> {
        let mut inner = e;
        loop {
            match inner.kind {
                E::DropTemps(next) | E::Use(next, _) | E::AddrOf(_, _, next) => inner = next,
                _ => break,
            }
        }
        self.expr_local(inner)
    }

    pub(super) fn expr_local(&self, e: &Expr<'tcx>) -> Option<hir::HirId> {
        let E::Path(ref path) = e.kind else {
            return None;
        };
        match self.check.qpath_res(path, e.hir_id) {
            Res::Local(id) => Some(id),
            _ => None,
        }
    }

    // Recognize iteration sources whose items carry a unique hash key. Values
    // of a map are deliberately excluded: duplicates there would make an
    // insertion race order-dependent.
    fn unique_key_source(&mut self, source: &'tcx Expr<'tcx>, pat: &Pat<'tcx>) -> Option<hir::HirId> {
        if let E::MethodCall(segment, receiver, [], _) = source.kind {
            let method = self.check.type_dependent_def_id(source.hir_id)?;
            if method.is_local() || self.tcx.crate_name(method.krate).as_str() != "std"
                || self.tcx.trait_of_assoc(method).is_some()
            {
                return None;
            }
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            if self.program.types.hash_map(receiver_ty) {
                return match segment.ident.as_str() {
                    "keys" => Self::single_pattern_binding(pat),
                    "iter" => Self::map_key_binding(pat),
                    _ => None,
                };
            }
            if self.program.types.hash_set(receiver_ty) && segment.ident.as_str() == "iter" {
                return Self::single_pattern_binding(pat);
            }
        }
        let source_ty = self.check.expr_ty(source).peel_refs();
        if self.program.types.hash_set(source_ty) {
            return Self::single_pattern_binding(pat);
        }
        if self.program.types.hash_map(source_ty) {
            return Self::map_key_binding(pat);
        }
        None
    }

    fn structural_clone_call(&mut self, e: &Expr<'tcx>) -> bool {
        let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
            return false;
        };
        let cloned = self.check.expr_ty(e).peel_refs();
        self.tcx.lang_items().clone_fn() == Some(id)
            && self.program.types.cloneable_data(cloned)
            && !self.program.types.handwritten_clone_data(cloned)
    }

    fn standard_clone_of_key(
        &mut self,
        e: &Expr<'tcx>,
        key: hir::HirId,
        depth: u32,
    ) -> bool {
        if depth > 12 || self.check.expr_ty(e).peel_refs() != self.check.node_type(key).peel_refs() {
            return false;
        }
        match e.kind {
            E::Path(_) => self.expr_local(e) == Some(key),
            E::MethodCall(segment, receiver, [], _) if segment.ident.as_str() == "clone" => {
                self.structural_clone_call(e)
                    && self.standard_clone_of_key(receiver, key, depth + 1)
            }
            E::Unary(UnOp::Deref, inner) if !self.check.is_method_call(e) => {
                self.standard_clone_of_key(inner, key, depth + 1)
            }
            E::DropTemps(inner) | E::Use(inner, _) => {
                self.standard_clone_of_key(inner, key, depth + 1)
            }
            E::Block(block, _) => {
                block.stmts.is_empty()
                    && block
                        .expr
                        .is_some_and(|inner| self.standard_clone_of_key(inner, key, depth + 1))
            }
            _ => false,
        }
    }

    // Data usable inside an order-free rebuild iteration. This is intentionally
    // narrower than ordinary translation: constructor and structural clone
    // evaluation only, with no indexing, arithmetic, user calls or reads of an
    // output container. Reads of immutable outer state are stable because the
    // admitted loop cannot mutate that state.
    fn rebuild_data_expr(
        &mut self,
        e: &Expr<'tcx>,
        outputs: &HashSet<hir::HirId>,
        depth: u32,
    ) -> bool {
        if depth > 24 {
            return false;
        }
        let scan = |this: &mut Self, inner: &Expr<'tcx>| {
            this.rebuild_data_expr(inner, outputs, depth + 1)
        };
        match e.kind {
            E::Lit(_) => true,
            E::Path(_) => self.expr_local(e).is_none_or(|id| !outputs.contains(&id)),
            E::MethodCall(segment, receiver, [], _) if segment.ident.as_str() == "clone" => {
                self.structural_clone_call(e)
                    && scan(self, receiver)
            }
            E::Call(fun, args) => {
                let constructor = matches!(
                    fun.kind,
                    E::Path(ref path)
                        if matches!(
                            self.check.qpath_res(path, fun.hir_id),
                            Res::Def(hir::def::DefKind::Ctor(..), _)
                        )
                );
                constructor && args.iter().all(|arg| scan(self, arg))
            }
            E::Struct(_, fields, hir::StructTailExpr::None) => {
                fields.iter().all(|field| scan(self, field.expr))
            }
            E::Tup(parts) | E::Array(parts) => parts.iter().all(|part| scan(self, part)),
            E::Unary(UnOp::Deref, inner) if !self.check.is_method_call(e) => scan(self, inner),
            E::Unary(UnOp::Not, inner)
                if !self.check.is_method_call(e) && matches!(
                    self.check.expr_ty(e).peel_refs().kind(),
                    ty::Bool | ty::Int(_) | ty::Uint(_)
                ) =>
            {
                scan(self, inner)
            }
            E::Block(block, _) => {
                block.stmts.is_empty() && block.expr.is_some_and(|inner| scan(self, inner))
            }
            E::DropTemps(inner) | E::Use(inner, _) => scan(self, inner),
            _ => false,
        }
    }

    fn standard_hash_new(&mut self, e: &Expr<'tcx>) -> bool {
        let E::Call(fun, []) = e.kind else {
            return false;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        let output = self.check.expr_ty(e).peel_refs();
        (self.program.types.hash_map(output) || self.program.types.hash_set(output))
            && self.tcx.item_name(id).as_str() == "new"
            && self.tcx.trait_of_assoc(id).is_none()
            && matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc")
    }

    fn fresh_hash_locals(&mut self, body: &'tcx Expr<'tcx>) -> HashSet<hir::HirId> {
        let mut fresh = HashSet::new();
        let E::Block(block, _) = body.kind else {
            return fresh;
        };
        for stmt in block.stmts {
            let StmtKind::Let(local) = stmt.kind else {
                continue;
            };
            let Some(init) = local.init else {
                continue;
            };
            if self.standard_hash_new(init)
                && let PatKind::Binding(_, key, _, None) = local.pat.kind
            {
                fresh.insert(key);
            }
        }
        fresh
    }

    fn ordered_iter_source(
        &mut self,
        source: &'tcx Expr<'tcx>,
        outputs: &HashSet<hir::HirId>,
        depth: u32,
    ) -> bool {
        if depth > 8 {
            return false;
        }
        let E::MethodCall(segment, receiver, [], _) = source.kind else {
            return false;
        };
        if segment.ident.as_str() == "enumerate" {
            let standard_enumerate = self
                .check
                .type_dependent_def_id(source.hir_id)
                .is_some_and(|id| {
                    self.tcx.item_name(id).as_str() == "enumerate"
                        && self.tcx.trait_of_assoc(id) == self.tcx.lang_items().iterator_trait()
                });
            return standard_enumerate && self.ordered_iter_source(receiver, outputs, depth + 1);
        }
        if segment.ident.as_str() != "iter" {
            return false;
        }
        self.check
            .type_dependent_def_id(source.hir_id)
            .is_some_and(|id| self.inherent_slice_method(id, &["iter"]))
            && self.rebuild_data_expr(receiver, outputs, 0)
    }

    // Analyze a nested for desugaring without lowering it. The admitted
    // sources are ordered slice snapshots and structural enumerate adapters;
    // the body is then checked with the same insertion-only rule. Effects on
    // fresh containers are local to one outer iteration, while shared outputs
    // still have to use the outer unique key.
    fn rebuild_nested_for(
        &mut self,
        e: &Expr<'tcx>,
        key: hir::HirId,
        outputs: &HashSet<hir::HirId>,
        fresh: &HashSet<hir::HirId>,
        depth: u32,
    ) -> (bool, u32) {
        let E::Match(head, arms, MatchSource::ForLoopDesugar) = e.kind else {
            return (false, 0);
        };
        let E::Call(_, [source]) = head.kind else {
            return (false, 0);
        };
        let [outer] = arms else {
            return (false, 0);
        };
        let E::Loop(block, None, LoopSource::ForLoop, _) = outer.body.kind else {
            return (false, 0);
        };
        let Ok((_, some)) = Self::for_loop_step(block) else {
            return (false, 0);
        };
        if !self.ordered_iter_source(source, outputs, 0) {
            return (false, 0);
        }
        self.rebuild_effect_expr_with_fresh(some.body, key, outputs, fresh, depth + 1)
    }

    fn rebuild_effect_expr_with_fresh(
        &mut self,
        e: &Expr<'tcx>,
        key: hir::HirId,
        outputs: &HashSet<hir::HirId>,
        fresh: &HashSet<hir::HirId>,
        depth: u32,
    ) -> (bool, u32) {
        if depth > 24 {
            return (false, 0);
        }
        match e.kind {
            E::MethodCall(segment, receiver, args, _) if segment.ident.as_str() == "insert" => {
                let Some(output) = self.expr_local(receiver) else {
                    return (false, 0);
                };
                let shared = outputs.contains(&output);
                let fresh_output = fresh.contains(&output);
                if !shared && !fresh_output {
                    return (false, 0);
                }
                let output_ty = self.check.expr_ty(receiver).peel_refs();
                let value_args = if self.program.types.hash_map(output_ty) && args.len() == 2 {
                    &args[1..]
                } else if self.program.types.hash_set(output_ty) && args.len() == 1 {
                    &args[..0]
                } else {
                    return (false, 0);
                };
                let standard_insert = self
                    .check
                    .type_dependent_def_id(e.hir_id)
                    .is_some_and(|id| {
                        self.tcx.trait_of_assoc(id).is_none()
                            && matches!(self.tcx.crate_name(id.krate).as_str(), "std" | "alloc")
                    });
                if !standard_insert || !self.program.types.cloneable_data(output_ty) {
                    return (false, 0);
                }
                let key_is_exact = if shared {
                    self.standard_clone_of_key(&args[0], key, 0)
                } else {
                    self.rebuild_data_expr(&args[0], outputs, 0)
                };
                if !key_is_exact {
                    return (false, 0);
                }
                let values = value_args
                    .iter()
                    .all(|value| self.rebuild_data_expr(value, outputs, 0));
                (values, 1)
            }
            E::If(cond, then, otherwise) => {
                let condition = match cond.kind {
                    E::Let(let_expr) => self.rebuild_data_expr(let_expr.init, outputs, 0),
                    _ => Self::pure_total_expr(self.tcx, &self.check, cond, 0),
                };
                if !condition {
                    return (false, 0);
                }
                let (yes, yes_inserts) = self.rebuild_effect_expr_with_fresh(then, key, outputs, fresh, depth + 1);
                let (no, no_inserts) = otherwise
                    .map(|no| self.rebuild_effect_expr_with_fresh(no, key, outputs, fresh, depth + 1))
                    .unwrap_or((true, 0));
                (yes && no, yes_inserts + no_inserts)
            }
            E::Block(block, _) => {
                let mut inserts = 0;
                for stmt in block.stmts {
                    let (valid, count) = match stmt.kind {
                        StmtKind::Let(local) => {
                            if local.els.is_some() {
                                (false, 0)
                            } else {
                                (
                                    local.init.is_some_and(|init| {
                                        self.rebuild_data_expr(init, outputs, 0)
                                            || matches!(
                                                local.pat.kind,
                                                PatKind::Binding(_, local_key, _, None)
                                                    if fresh.contains(&local_key)
                                            ) && self.standard_hash_new(init)
                                    }),
                                    0,
                                )
                            }
                        }
                        StmtKind::Expr(inner) | StmtKind::Semi(inner) => {
                            self.rebuild_effect_expr_with_fresh(inner, key, outputs, fresh, depth + 1)
                        }
                        StmtKind::Item(_) => (false, 0),
                    };
                    if !valid {
                        return (false, 0);
                    }
                    inserts += count;
                }
                if let Some(tail) = block.expr {
                    let (valid, count) = self.rebuild_effect_expr_with_fresh(tail, key, outputs, fresh, depth + 1);
                    if !valid {
                        return (false, 0);
                    }
                    inserts += count;
                }
                (true, inserts)
            }
            E::Match(.., MatchSource::ForLoopDesugar) => {
                self.rebuild_nested_for(e, key, outputs, fresh, depth + 1)
            }
            E::DropTemps(inner) | E::Use(inner, _) => {
                self.rebuild_effect_expr_with_fresh(inner, key, outputs, fresh, depth + 1)
            }
            _ => (self.rebuild_data_expr(e, outputs, 0), 0),
        }
    }

    // Rebuilding unordered containers from unique keys is independent of the
    // source hash order when insertions are the only cross-iteration effect
    // and every insertion key is exactly the current source key. Since source
    // keys are unique, insertions commute; fresh or per-item values cannot
    // affect another iteration. This is a proof about unique-key insertion,
    // not a match on any particular source function.
    fn order_free_rebuild_loop(
        &mut self,
        source: &'tcx Expr<'tcx>,
        pat: &Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> bool {
        struct InsertScan<'a, 'tcx> {
            lower: &'a Lower<'a, 'tcx>,
            outputs: HashSet<hir::HirId>,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for InsertScan<'_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if let E::MethodCall(segment, receiver, _, _) = e.kind
                    && segment.ident.as_str() == "insert"
                    && let Some(local) = self.lower.expr_local(receiver)
                {
                    self.outputs.insert(local);
                }
                intravisit::walk_expr(self, e);
            }
        }
        let Some(key) = self.unique_key_source(source, pat) else {
            return false;
        };
        let mut outputs = {
            let mut scan = InsertScan {
                lower: self,
                outputs: HashSet::new(),
            };
            scan.visit_expr(body);
            scan.outputs
        };
        let fresh = self.fresh_hash_locals(body);
        outputs.retain(|output| !fresh.contains(output));
        if outputs.is_empty() {
            return false;
        }
        let (valid, inserts) =
            self.rebuild_effect_expr_with_fresh(body, key, &outputs, &fresh, 0);
        valid && inserts > 0
    }

    // A tree of slice iterators has no per-item effects. Match each leaf
    // against the corresponding binding so a mutable element remains a
    // write through to its own slice, even inside nested pairs.
    fn slice_zip_places(
        &self,
        source: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
        places: &mut Vec<(hir::HirId, &'tcx Expr<'tcx>)>,
    ) -> bool {
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let PatKind::Tuple([first, second], dots) = pat.kind
            && dots.as_opt_usize().is_none()
        {
            return self.slice_zip_places(left, first, places)
                && self.slice_zip_places(right, second, places);
        }
        let E::MethodCall(_, place, [], _) = source.kind else {
            return false;
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind else {
            return false;
        };
        let ty = self.check.expr_ty(place).peel_refs();
        if !self
            .check
            .type_dependent_def_id(source.hir_id)
            .is_some_and(|id| self.inherent_slice_method(id, &["iter", "iter_mut"]))
            || !self.local_field_place(place)
            || !(ty.is_array()
                || ty.is_slice()
                || ty.ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            || !matches!(self.check.pat_ty(pat).kind(), ty::Ref(_, item, _) if item.is_primitive()
                || matches!(item.kind(), ty::Param(_)) && self.program.types.is_copy(*item))
        {
            return false;
        }
        places.push((key, place));
        true
    }

    fn const_usize_expr(&self, expr: &Expr<'tcx>) -> Option<u128> {
        if let E::Lit(lit) = expr.kind
            && let LitKind::Int(value, _) = lit.node
        {
            return Some(value.get());
        }
        let E::Path(ref path) = expr.kind else {
            return None;
        };
        if let Res::Def(DefKind::ConstParam, id) = self.check.qpath_res(path, expr.hir_id) {
            if self.check.expr_ty(expr) != self.tcx.types.usize {
                return None;
            }
            let index = self
                .tcx
                .generics_of(self.id)
                .param_def_id_to_index(self.tcx, id)?;
            let value = self
                .key
                .args?
                .get(index as usize)
                .and_then(|arg| arg.as_const())
                .and_then(|c| c.try_to_value())?;
            if value.ty != self.tcx.types.usize {
                return None;
            }
            return value
                .try_to_bits(self.tcx, ty::TypingEnv::fully_monomorphized())
                .map(u128::from);
        }
        let Res::Def(DefKind::Const | DefKind::AssocConst, id) =
            self.check.qpath_res(path, expr.hir_id)
        else {
            return None;
        };
        if self.check.expr_ty(expr) != self.tcx.types.usize {
            return None;
        }
        let args = self.check.node_args(expr.hir_id);
        if args.len() != self.tcx.generics_of(id).count()
            || args.has_non_region_param()
            || args.has_escaping_bound_vars()
        {
            return None;
        }
        let constant = rustc_middle::mir::UnevaluatedConst::new(id, args);
        let value = self
            .tcx
            .const_eval_resolve(
                ty::TypingEnv::fully_monomorphized(),
                constant,
                expr.span,
            )
            .ok()?;
        value
            .try_to_bits(rustc_abi::Size::from_bits(self.tcx.data_layout.pointer_size().bits()))
            .map(u128::from)
    }

    fn const_exclusive_usize_range(&self, expr: &Expr<'tcx>) -> Option<(u128, u128)> {
        if !matches!(self.check.expr_ty(expr).kind(), ty::Adt(def, args)
            if self.tcx.is_lang_item(def.did(), crate::LangItem::Range)
                && args.type_at(0) == self.tcx.types.usize)
        {
            return None;
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = expr.kind else {
            return None;
        };
        let mut start = None;
        let mut end = None;
        for field in fields {
            let value = self.const_usize_expr(field.expr)?;
            match field.ident.name.as_str() {
                "start" => start = Some(value),
                "end" => end = Some(value),
                _ => return None,
            }
        }
        Some((start?, end?))
    }

    fn uses_mutable_array_chunk_index(&self, body: &'tcx Expr<'tcx>, key: hir::HirId) -> bool {
        struct Scan<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            found: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, '_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if let E::Index(base, index, _) = expr.kind
                    && let E::Path(ref path) = index.kind
                    && self.lower.check.qpath_res(path, index.hir_id) == Res::Local(self.key)
                    && self.lower.mutable_array_chunk_local(base).is_some()
                {
                    self.found = true;
                    return;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan {
            lower: self,
            key,
            found: false,
        };
        scan.visit_expr(body);
        scan.found
    }

    fn loop_control_free(body: &Expr<'tcx>) -> bool {
        struct Scan {
            depth: usize,
            bad: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                match expr.kind {
                    E::Closure(_) => return,
                    E::Loop(..) => {
                        self.depth += 1;
                        intravisit::walk_expr(self, expr);
                        self.depth -= 1;
                        return;
                    }
                    E::Break(..) | E::Continue(_) if self.depth == 0 => {
                        self.bad = true;
                        return;
                    }
                    _ => {}
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan { depth: 0, bad: false };
        scan.visit_expr(body);
        !scan.bad
    }

    pub(super) fn mutable_zip_leaf_place(&self, expr: &Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if self.direct_mutable_array_chunks_parts(expr).is_some() {
            return None;
        }
        let E::MethodCall(_, place, [], _) = expr.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        if !self.inherent_slice_method(id, &["iter_mut"])
            || self.symbolic_array_chunks(place, "as_chunks_mut").is_some()
        {
            return None;
        }
        let ty = self.check.expr_ty(place).peel_refs();
        (ty.is_array()
            || ty.is_slice()
            || ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
        .then_some(place)
    }


    // The loop binds the ordinal, while the adapter steps were lowered for the
    // element itself. Read the element first and point the steps at it.
    fn index_zip_leaf(
        &mut self,
        base: &'tcx Expr<'tcx>,
        item: &str,
        binder: &str,
        steps: &mut Vec<String>,
        value: &mut String,
    ) -> Result<(), String> {
        // A copied source already reads its element at this ordinal.
        if steps.iter().any(|step| {
            step.starts_with("let baIterIndex") && step.ends_with(&format!(": u64 = {item}"))
        }) {
            return Ok(());
        }
        let element = self.unique_local("baZipElement".into());
        let read = format!("let {element} = {}[{binder}]", self.expr(base)?);
        let name = [(item.to_owned(), element)];
        for step in steps.iter_mut() {
            *step = crate::program::rename_words(step, &name);
        }
        *value = crate::program::rename_words(value, &name);
        steps.insert(0, read);
        Ok(())
    }

    // A zip leaf made only of position-preserving adaptors (map, copied,
    // cloned) over slice or Vec storage iterates exactly at the loop ordinal:
    // no element is skipped or reordered, so the per-iteration adapter steps
    // line up with the zip ordinal one-to-one. Returns the underlying storage
    // expression when the whole chain is aligned.
    fn aligned_zip_leaf_base<'a>(&self, mut expr: &'a Expr<'tcx>) -> Option<&'a Expr<'tcx>> {
        loop {
            let E::MethodCall(_, recv, args, _) = expr.kind else {
                return None;
            };
            let id = self.check.type_dependent_def_id(expr.hir_id)?;
            let name = self.tcx.item_name(id).as_str().to_string();
            let core = !id.is_local() && self.tcx.crate_name(id.krate).as_str() == "core";
            if core && self.tcx.trait_of_assoc(id).is_none() && args.is_empty()
                && matches!(name.as_str(), "iter")
            {
                let ty = self.check.expr_ty(recv).peel_refs();
                return (ty.is_array()
                    || ty.is_slice()
                    || ty.ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
                .then_some(recv);
            }
            let iterator_adaptor = self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator));
            if iterator_adaptor
                && args.len() <= 1
                && matches!(name.as_str(), "map" | "copied" | "cloned")
            {
                expr = recv;
                continue;
            }
            if core && self.tcx.trait_of_assoc(id).is_none() && args.len() == 1
                && matches!(name.as_str(), "iter")
            {
                expr = recv;
                continue;
            }
            return None;
        }
    }


    // Flatten a left-associative zip tree while keeping leaf order. Exactly
    // one leaf may be a mutable slice/array iterator; the other leaves are
    // validated later as indexed or positional sources.
    // A `while let Some(..) = it.next()` loop over a lazy zip chain ending in
    // `rev()` whose leaves are plain slice iteration. Zip over slice iterators
    // tracks one shared length: the minimum of the leaf lengths, and reverse
    // pulls read every leaf at one common descending index — the excess of a
    // longer leaf is discarded from its back, never observed. The loop is
    // therefore exactly a countdown over that shared index space. Leaves that
    // are not plain slice iteration, or any use of the cursor local outside
    // the recognized next() calls, keep the body untranslated.
    // A reverse-pull zip chain over plain slice iteration: `zip` tree of
    // slice iter leaves optionally closed by `rev`. Construction is entirely
    // effect-free, so the chain can be deferred to its consuming loop without
    // moving any effect. Returns the zip tree and whether `rev` is present.
    pub(super) fn rev_zip_chain_tree(
        &self,
        init: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, bool)> {
        if let E::MethodCall(_, inner, [], _) = init.kind
            && self.iterator_method(init, "rev")
        {
            return Some((inner, false));
        }
        if self.iterator_method(init, "zip") {
            return Some((init, true));
        }
        let _ = init;
        None
    }

    pub(super) fn rev_zip_while_next(
        &mut self,
        local: &hir::LetExpr<'tcx>,
        body: &'tcx Expr<'tcx>,
        loop_id: hir::HirId,
        labeled: bool,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, [], _) = local.init.kind else {
            return Ok(None);
        };
        if !self.iterator_method(local.init, "next") {
            return Ok(None);
        }
        let Some(key) = self.expr_local(receiver) else {
            return Ok(None);
        };
        let Some(&chain) = self.lazy_iterators.get(&key) else {
            return Ok(None);
        };
        // The cursor local is consumed by this loop; any other use has no
        // value representation and fails conservatively on its own.
        let (tree, forward) = if let E::MethodCall(_, inner, [], _) = chain.kind
            && self.iterator_method(chain, "rev")
        {
            (inner, false)
        } else {
            (chain, true)
        };
        let Some(inner_pat) = self.some_payload(local.pat) else {
            return Err("rev zip while pattern".into());
        };
        let mut leaves = Vec::new();
        if !self.nested_zip_leaves(tree, inner_pat, &mut leaves) {
            return Err("rev zip while leaves".into());
        }
        if leaves.len() < 2 {
            return Err("rev zip while leaves".into());
        }
        let mut parts = Vec::new();
        let mut mutable_roots: Vec<hir::HirId> = Vec::new();
        for (mutable, source, pat, _lazy) in leaves {
            if mutable {
                // A mutable leaf writes through shared slice storage at the
                // common index. Disjointness is only provable for distinct
                // root locals; overlapping or unproven owners stay TODO.
                let Some(place) = self.mutable_zip_leaf_place(source) else {
                    return Err("rev zip mutable leaf".into());
                };
                let Some(root) = self.expr_local(place) else {
                    return Err("rev zip mutable leaf owner".into());
                };
                if mutable_roots.contains(&root) {
                    return Err("rev zip mutable leaf alias".into());
                }
                mutable_roots.push(root);
                let PatKind::Binding(hir::BindingMode::NONE, pat_key, _ident, None) = pat.kind
                else {
                    return Err("rev zip leaf binding".into());
                };
                if !matches!(
                    self.check.instantiate(self.check.node_type(pat.hir_id)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return Err("rev zip leaf binding".into());
                }
                parts.push((place, pat_key, true));
                continue;
            }
            let base = if let E::MethodCall(_, recv, [], _) = source.kind
                && let Some(id) = self.check.type_dependent_def_id(source.hir_id)
                && self.inherent_slice_method(id, &["iter"])
            {
                recv
            } else {
                let peeled = self.check.expr_ty(source).peel_refs();
                let sequence = peeled.is_slice()
                    || peeled.is_array()
                    || peeled
                        .ty_adt_def()
                        .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()));
                if !sequence {
                    return Err("rev zip leaf".into());
                }
                source
            };
            // Reverse or forward, every leaf element is copied out of shared
            // storage: only plain copy data keeps the borrowed element exact.
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let source_ty = self.check.expr_ty(base).peel_refs();
            let element = match source_ty.kind() {
                ty::Slice(item) | ty::Array(item, _) => *item,
                ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    args.type_at(0)
                }
                _ => return Err("rev zip leaf item".into()),
            };
            let _ = env;
            if !self.plain_copy_data(element) {
                return Err("rev zip leaf item".into());
            }
            let PatKind::Binding(hir::BindingMode::NONE, pat_key, _, None) = pat.kind else {
                return Err("rev zip leaf binding".into());
            };
            parts.push((base, pat_key, false));
        }
        // Lengths are fixed when the iterators are created; snapshot them
        // before the loop so mutation inside cannot affect the countdown.
        let n = loop_id.local_id.as_u32();
        let at = format!("baRevAt{n}");
        // Every next() step freezes its own index: a later inner next()
        // advances the shared cursor, and write-through accesses of an outer
        // step must still reach the element that step pulled in Rust.
        let step = format!("baRevStep{n}");
        let mut len_expr: Option<String> = None;
        let mut setup = Vec::new();
        let mut lines = Vec::new();
        let mut leaf_records: Vec<(String, bool)> = Vec::new();
        for (index, (base, key, mutable)) in parts.iter().enumerate() {
            if *mutable {
                let mut place_setup = Vec::new();
                let Some((access, len)) =
                    self.mutable_iteration_place(base, &mut place_setup, &step)?
                else {
                    return Err("rev zip mutable place".into());
                };
                setup.extend(place_setup);
                self.bindings.insert(*key, access.clone());
                leaf_records.push((access, true));
                let len_name = format!("baRevLen{n}x{index}");
                setup.push(format!("let {len_name}: u64 = {len}"));
                len_expr = Some(match len_expr {
                    None => len_name,
                    Some(rest) => format!("if {rest} < {len_name} {{ {rest} }} else {{ {len_name} }}"),
                });
                continue;
            }
            let len = format!("baRevLen{n}x{index}");
            setup.push(format!("let {len}: u64 = {}.len()", self.expr(base)?));
            len_expr = Some(match len_expr {
                None => len,
                Some(rest) => format!("if {rest} < {len} {{ {rest} }} else {{ {len} }}"),
            });
            let name = self.local_name(*key);
            let access = format!("{}[{step}]", self.expr(base)?);
            leaf_records.push((access.clone(), false));
            lines.push(format!("let {name} = {access}"));
        }
        let len_expr = len_expr.ok_or("rev zip leaves")?;
        setup.push(format!("let {at}: u64 = {len_expr}"));
        // The cursor is consumed by this loop: drop the deferred chain before
        // lowering the body, so nested statement blocks do not flag it as
        // unused and any other use of the local fails for lack of a value.
        self.lazy_iterators.remove(&key);
        self.rev_zip_cursors.insert(key, (at.clone(), step.clone(), leaf_records));
        let body_result = self.loop_body(loop_id, labeled, body);
        self.rev_zip_cursors.remove(&key);
        let body_code = body_result?;
        lines.push(body_code);
        let inner = lines.join("\n    ");
        let step_line = if forward {
            // Forward zip pulls ascending: the countdown model does not apply,
            // so forward chains are not this dissolution.
            return Err("rev zip forward".into());
        } else {
            format!("{at} -= 1\n    let {step}: u64 = {at}")
        };
        let loop_code = format!("while {at} > 0 {{\n    {step_line}\n    {inner}\n}}");
        setup.push(loop_code);
        Ok(Some(block(&setup)))
    }

    // One inner `it.next().expect(..)` step of a dissolved reverse zip loop.
    // Zip pull order is positional, so the inner next consumes exactly one
    // more countdown step of the same shared index space. None means the
    // countdown already reached zero, where expect diverges: the assert has
    // exactly that behavior in Blood.
    pub(super) fn rev_zip_inner_next(
        &mut self,
        local: &hir::LetStmt<'tcx>,
    ) -> Result<Option<Vec<String>>, String> {
        let Some(init) = local.init else { return Ok(None) };
        let E::MethodCall(expect, next_call, [_message], _) = init.kind else {
            return Ok(None);
        };
        let Some(expect_id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(None);
        };
        if !self.is_option_method(expect_id) || expect.ident.name.as_str() != "expect" {
            return Ok(None);
        }
        let E::MethodCall(_, receiver, [], _) = next_call.kind else {
            return Ok(None);
        };
        if !self.iterator_method(next_call, "next") {
            return Ok(None);
        }
        let Some(key) = self.expr_local(receiver) else {
            return Ok(None);
        };
        let Some((at, outer_step, leaves)) = self.rev_zip_cursors.get(&key).cloned() else {
            return Ok(None);
        };
        fn flatten<'p>(mut pat: &'p Pat<'p>, out: &mut Vec<&'p Pat<'p>>) -> bool {
            loop {
                let PatKind::Tuple([left, right], dots) = pat.kind else {
                    return false;
                };
                if dots.as_opt_usize().is_some() {
                    return false;
                }
                if matches!(left.kind, PatKind::Tuple(..)) {
                    out.push(right);
                    pat = left;
                    continue;
                }
                out.push(right);
                out.push(left);
                break;
            }
            out.reverse();
            true
        }
        let mut ordered = Vec::new();
        if !flatten(local.pat, &mut ordered) || ordered.len() != leaves.len() {
            return Err("rev zip inner pattern".into());
        }
        let step_var = format!("{at}Inner");
        let mut lines = vec![
            format!("assert {at} > 0"),
            format!("{at} -= 1"),
            format!("let {step_var}: u64 = {at}"),
        ];
        for ((access, mutable), pat) in leaves.iter().zip(ordered.iter()) {
            let PatKind::Binding(hir::BindingMode::NONE, pat_key, _, None) = pat.kind else {
                return Err("rev zip inner binding".into());
            };
            // The stored access text freezes the outer step index. This inner
            // step pulled its own elements at its own index, so the same
            // access shape applies with the inner step variable substituted.
            // The access text embeds the frozen outer step variable, a unique
            // generated name. Substituting the inner step token rewrites every
            // position this step pulled, including chunk window offsets.
            let inner_access = access.replace(&outer_step, &step_var);
            if *mutable {
                self.bindings.insert(pat_key, inner_access);
            } else {
                let name = self.local_name(pat_key);
                lines.push(format!("let {name} = {inner_access}"));
            }
        }
        Ok(Some(lines))
    }

    fn nested_zip_leaves(
        &self,
        source: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
        leaves: &mut Vec<(bool, &'tcx Expr<'tcx>, &'tcx Pat<'tcx>, Option<hir::HirId>)>,
    ) -> bool {
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let PatKind::Tuple([first, second], dots) = pat.kind
            && dots.as_opt_usize().is_none()
        {
            return self.nested_zip_leaves(left, first, leaves)
                && self.nested_zip_leaves(right, second, leaves);
        }
        let mut expr = source;
        let mut lazy_key = None;
        if let E::Path(ref path) = source.kind
            && let Res::Local(key) = self.check.qpath_res(path, source.hir_id)
            && let Some(&init) = self.lazy_iterators.get(&key)
        {
            expr = init;
            lazy_key = Some(key);
        }
        let mutable = self.mutable_zip_leaf_place(expr).is_some();
        leaves.push((mutable, source, pat, lazy_key));
        true
    }

    // Flatten a zip tree in evaluation order, marking the leaves that write
    // through chunks whose width is a const parameter.
    fn symbolic_chunk_leaves(
        &self,
        source: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
        leaves: &mut Vec<ChunkLeaf<'tcx>>,
    ) -> bool {
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
        {
            let PatKind::Tuple([first, second], dots) = pat.kind else {
                return false;
            };
            return dots.as_opt_usize().is_none()
                && self.symbolic_chunk_leaves(left, first, leaves)
                && self.symbolic_chunk_leaves(right, second, leaves);
        }
        let lazy = self
            .expr_local(source)
            .and_then(|key| Some((key, *self.lazy_iterators.get(&key)?)));
        let init = lazy.map_or(source, |(_, init)| init);
        let mutable = if let E::MethodCall(_, receiver, [], _) = init.kind
            && let Some(id) = self.check.type_dependent_def_id(init.hir_id)
            && self.inherent_slice_method(id, &["iter_mut"])
        {
            self.symbolic_array_chunks(receiver, "as_chunks_mut")
                .map(|(base, width)| (base, ChunkWidth::Const(width), lazy.map(|(key, _)| key)))
        } else if let E::MethodCall(_, receiver, [width], _) = init.kind
            && let Some(id) = self.check.type_dependent_def_id(init.hir_id)
            && self.inherent_slice_method(id, &["chunks_exact_mut"])
        {
            // A mutable fixed-width chunk leaf over slice or Vec storage. The
            // width is a runtime value materialized once before the loop.
            Some((receiver, ChunkWidth::Runtime(width), lazy.map(|(key, _)| key)))
        } else {
            None
        };
        leaves.push((source, pat, mutable));
        true
    }

    // Flatten a left-associative zip tree whose leaves are fixed-size chunk
    // iterators. Exactly one leaf may be mutable; the others are shared. The
    // constructors are effect-free once their owners are proven stable, so the
    // whole chain can be scanned at one ordinal without materializing cursors.
    fn fixed_chunk_zip_parts(
        &self,
        source: &'tcx Expr<'tcx>,
        pat: &'tcx Pat<'tcx>,
        mutable: &mut Option<(&'tcx Expr<'tcx>, u64, &'tcx Pat<'tcx>, Option<hir::HirId>)>,
        shared: &mut Vec<(&'tcx Expr<'tcx>, &'tcx Pat<'tcx>)>,
    ) -> bool {
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let PatKind::Tuple([first, second], dots) = pat.kind
            && dots.as_opt_usize().is_none()
        {
            return self.fixed_chunk_zip_parts(left, first, mutable, shared)
                && self.fixed_chunk_zip_parts(right, second, mutable, shared);
        }
        let mut expr = source;
        let mut lazy_key = None;
        if let E::Path(ref path) = source.kind
            && let Res::Local(key) = self.check.qpath_res(path, source.hir_id)
            && let Some(&init) = self.lazy_iterators.get(&key)
        {
            expr = init;
            lazy_key = Some(key);
        }
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return false;
        };
        let Some(method) = self.check.type_dependent_def_id(expr.hir_id) else {
            return false;
        };
        if self.tcx.crate_name(method.krate).as_str() != "core" {
            return false;
        }
        match self.tcx.item_name(method).as_str() {
            "iter_mut" => {
                if mutable.is_some() {
                    return false;
                }
                let Some((base, width, _)) = self.direct_mutable_array_chunks_parts(expr) else {
                    return false;
                };
                *mutable = Some((base, width, pat, lazy_key));
                true
            }
            "iter" => {
                let Some((base, _, _, _)) = self.direct_array_chunks_parts(receiver) else {
                    return false;
                };
                if self.expr_local(base).is_none() {
                    return false;
                }
                shared.push((source, pat));
                true
            }
            _ => false,
        }
    }

    pub(super) fn zip_length(
        &mut self,
        source: &'tcx Expr<'tcx>,
        left_len: &str,
        right_len: &str,
        take: Option<&'tcx Expr<'tcx>>,
        setup: &mut Vec<String>,
    ) -> Code {
        let len = self.unique_local(format!("baZipLen{}", source.hir_id.local_id.as_u32()));
        setup.push(format!(
            "let {len} = if {left_len} < {right_len} {{ {left_len} }} else {{ {right_len} }}"
        ));
        if let Some(limit) = take {
            let limit = self.expr(limit)?;
            setup.push(format!("if {limit} < {len} {{ {len} = {limit} }}"));
        }
        Ok(len)
    }

    // Zip polls the left cursor first, even on the final pull when the
    // right side runs out. Do not truncate a local iterator to a slice size.
    fn local_chunk_zip(
        &mut self,
        head: hir::HirId,
        source: &'tcx Expr<'tcx>,
        pattern: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, left, [right], _) = source.kind else { return Ok(None) };
        let iterator = self.check.expr_ty(left);
        if !self.iterator_method(source, "zip")
            || !iterator.ty_adt_def().is_some_and(|def| def.did().is_local())
            || !self.check.expr_adjustments(left).is_empty()
        {
            return Ok(None);
        }
        let lazy = self.expr_local(right)
            .and_then(|id| self.lazy_iterators.get(&id).map(|&init| (id, init)));
        let chunks = lazy.map_or(right, |(_, init)| init);
        let E::MethodCall(_, receiver, [], _) = chunks.kind else { return Ok(None) };
        if !self.check.type_dependent_def_id(chunks.hir_id)
            .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
        {
            return Ok(None);
        }
        let (base, width) = if let Some((base, size, _)) = self.direct_mutable_array_chunks_parts(chunks) {
            (base, format!("{size}u64"))
        } else if let Some((base, size)) = self.symbolic_array_chunks(receiver, "as_chunks_mut") {
            (base, self.const_param(size)?)
        } else {
            return Ok(None);
        };
        let PatKind::Tuple([first, second], dots) = pattern.kind else {
            return Err("local chunk zip pair".into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = second.kind else {
            return Err("local chunk zip binding".into());
        };
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let zip = self.check.type_dependent_def_id(source.hir_id).ok_or("zip method")?;
        if dots.as_opt_usize().is_some() || iterator.needs_drop(self.tcx, env)
            || traits::iterator_method_overridden(self.tcx, env, zip, iterator)
            || !self.tcx.type_is_copy_modulo_regions(env, self.check.pat_ty(first))
        {
            return Err("unsupported local chunk zip".into());
        }
        let next = self.tcx.lang_items().get(crate::LangItem::IteratorNext)
            .ok_or("missing iterator next")?;
        let (target, types) = self.resolved(next, self.tcx.mk_args(&[iterator.into()]));
        if !target.is_local() || track_caller(self.tcx, target) {
            return Err("unsupported local chunk cursor".into());
        }
        if let Some((id, _)) = lazy {
            self.lazy_iterators.remove(&id);
        }
        let (place, total, offset) = self.mutable_array_chunk_owner(base)?
            .ok_or("local chunk zip owner")?;
        let suffix = source.hir_id.local_id.as_u32();
        let cursor = self.unique_local(format!("baZipCursor{suffix}"));
        let at = self.unique_local(format!("baZipAt{suffix}"));
        let current = self.unique_local(format!("baZipIndex{suffix}"));
        let len = self.unique_local(format!("baZipChunksLen{suffix}"));
        let binder = self.unique_local(format!("baZipItem{suffix}"));
        let mut setup = vec![
            format!("let {cursor}: {} = {}", self.ty(iterator)?, self.direct_value(left)?),
            format!("let {len}: u64 = {total} / {width}"),
            format!("let {at}: u64 = 0"),
        ];
        let next_key = self.call_key(target, types)?;
        let advance = self.invoke_instantiated(
            next_key, &[left], None, Some(types), Some(&[&cursor]), None,
        )?;
        let mut steps = vec![
            format!("if {at} == {len} {{ break }}"),
            format!("let {current}: u64 = {at}"),
            format!("{at} += 1"),
        ];
        self.bind_pattern(first, &binder, &mut steps)?;
        self.mutable_slice_chunks.insert(key, crate::lower::MutableSliceChunk {
            source: place, width, at: current,
            window: offset.map(|start| {
                let end = format!("({start}) + ({total})");
                (start, end)
            }),
        });
        let lowered = self.labeled(head, false, |this| this.expr(body));
        self.mutable_slice_chunks.remove(&key);
        steps.push(lowered?);
        setup.push(Self::opaque_loop(&advance, &binder, &steps));
        Ok(Some(block(&setup)))
    }

    pub(crate) fn for_loop_step(
        block: &'tcx hir::Block<'tcx>,
    ) -> Result<(&'tcx Expr<'tcx>, &'tcx hir::Arm<'tcx>), String> {
        let [stmt] = block.stmts else {
            return Err("for statements".into());
        };
        let StmtKind::Expr(next) = stmt.kind else {
            return Err("for next".into());
        };
        let E::Match(scrutinee, [_, some], MatchSource::ForLoopDesugar) = next.kind else {
            return Err("for arms".into());
        };
        Ok((scrutinee, some))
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
        let E::Loop(b, for_label, LoopSource::ForLoop, _) = outer.body.kind else {
            return Err("for loop".into());
        };
        let (scrutinee, some) = Self::for_loop_step(b)?;
        let PatKind::Struct(_, [field], _) = some.pat.kind else {
            return Err("for pattern".into());
        };
        if let Some((chunk, total)) = self.prepared_chunks.remove(&source.hir_id) {
            if for_label.is_some() { return Err("labeled exact chunk consumer".into()) }
            return self.prepared_chunk_loop(head, source, field.pat, some.body, chunk, total);
        }
        if let Some(repeated) = self.repeat_input
            && self.expr_local(source) == Some(repeated)
            && for_label.is_none()
            && matches!(field.pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
        {
            self.repeat_input = None;
            let mut steps = Vec::new();
            let item = self.expr(source)?;
            self.bind_pattern(field.pat, &item, &mut steps)?;
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            return Ok(format!("while true {}", block(&steps)));
        }
        // Double-ended zip trims excess items at the back before the
        // first poll. A countdown over the shared prefix keeps both
        // mutable bindings live, including updates before an early exit.
        if for_label.is_none()
            && let E::MethodCall(_, zip, [], _) = source.kind
            && self.iterator_method(source, "rev")
            && let E::MethodCall(_, a, [b], _) = zip.kind
            && self.iterator_method(zip, "zip")
            && let Some(left) = self.mutable_zip_leaf_place(a)
            && let Some(right) = self.mutable_zip_leaf_place(b)
            && [left, right].into_iter().all(|v| self.local_field_place(v)
                && self.builtin_projection(v)
                && self.program.types.vec_element(self.check.expr_ty(v).peel_refs()).is_some())
            && let PatKind::Tuple([x, y], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && let PatKind::Binding(hir::BindingMode::NONE, i, _, None) = x.kind
            && let PatKind::Binding(hir::BindingMode::NONE, j, _, None) = y.kind
        {
            let lhs = self.expr(left)?;
            let rhs = self.expr(right)?;
            let mut lines = Vec::new();
            let at = self.zip_length(zip, &format!("{lhs}.len()"), &format!("{rhs}.len()"), None, &mut lines)?;
            self.bindings.insert(i, format!("{lhs}[{at}]"));
            self.bindings.insert(j, format!("{rhs}[{at}]"));
            let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
            lines.push(format!("while {at} > 0 {}", block(&[format!("{at} -= 1"), body])));
            return Ok(block(&lines));
        }
        if for_label.is_none()
            && let Some(code) = self.grouped_row_updates(source, field.pat, some.body)?
        {
            return Ok(code);
        }
        if let Some(code) = self.cursor_for(head.hir_id, source.hir_id, field.pat, some.body)? {
            return Ok(code);
        }
        // IntoIterator for &mut ChunksExact advances the original cursor,
        // never a copied slice. Advance before the body so break and continue
        // leave its front offset at the same place as Rust.
        if for_label.is_none()
            && self.check.expr_ty(source) == self.check.expr_ty(head)
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cursor) = source.kind
            && self.expr_local(cursor).is_some()
            && let ty::Adt(def, args) = self.check.expr_ty(cursor).kind()
            && crate::types::is_chunks_exact(self.tcx, def.did())
            && args.types().next().is_some_and(|element| self.plain_copy_data(element))
            && matches!(field.pat.kind, PatKind::Wild | PatKind::Binding(hir::BindingMode::NONE, _, _, None))
            && let E::Call(fun, [_]) = scrutinee.kind
            && let E::Path(ref path) = fun.kind
            && let Some(next) = self.check.qpath_res(path, fun.hir_id).opt_def_id()
            && self.tcx.is_lang_item(next, crate::LangItem::IteratorNext)
        {
            let state = self.expr(cursor)?;
            let suffix = head.hir_id.local_id.as_u32();
            let start = self.unique_local(format!("baChunkStart{suffix}"));
            let row = self.unique_local(format!("baChunkRow{suffix}"));
            let mut steps = vec![
                format!("let {start} = {state}.front"),
                format!("{state}.front += {state}.chunk_size"),
                format!("let {row} = {state}.v[{start}..{state}.front]"),
            ];
            self.bind_pattern(field.pat, &row, &mut steps)?;
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            return Ok(format!("while {state}.front < {state}.back {}", block(&steps)));
        }
        if for_label.is_none()
            && matches!(self.program.functions[&self.key].map_visit, Some(MapVisit::Keys(id) | MapVisit::Entries(id)) if id == source.hir_id)
        {
            return self.map_visit_loop(source, head.hir_id, field.pat, some.body);
        }
        if for_label.is_none()
            && let Some(code) = self.shared_generic_table(source, head.hir_id, field.pat, some.body)?
        {
            return Ok(code);
        }
        if for_label.is_none()
            && let Some(code) = self.boxed_map_iteration(source, head.hir_id, field.pat, some.body)?
        {
            return Ok(code);
        }
        if for_label.is_none() && self.fixed_local(source)
            && self.check.expr_ty(source).ty_adt_def().is_some_and(|def|
                Some(def.did()) == crate::types::str_chars_def(self.tcx))
            && self.check.expr_ty(source) == self.check.expr_ty(head)
            && self.expr_local(source).is_some_and(|id| self.tcx.hir_body_owned_by(self.id.expect_local()).params
                .iter().any(|p|p.pat.hir_id == id))
        {
            // IntoIterator for Chars consumes the cursor as-is. Pull a
            // single scalar at a time so a missing edge stops immediately.
            let state = self.expr(source)?;
            let item = self.unique_local(format!("baScalar{}",head.hir_id.local_id.as_u32()));
            let mut steps = vec![
                format!("let {item}: u32 = std.text.scalar_at({state}.0, {state}.1)"),
                format!("{state}.1 += baCharWidth({item})"),
            ];
            self.helper("baCharWidth");
            self.bind_pattern(field.pat, &item, &mut steps)?;
            steps.push(self.labeled(head.hir_id,false,|this|this.expr(some.body))?);
            return Ok(format!("while {state}.1 < {state}.0.len() {}",block(&steps)));
        }
        if for_label.is_some() {
            // This path bypasses the write-back logic for mutable iterators.
            let ty::Ref(_, data, hir::Mutability::Not) = self.check.expr_ty(source).kind() else {
                return Err("labeled for loop".into());
            };
            if !matches!(data.kind(), ty::Array(elem, _) | ty::Slice(elem) if self.plain_copy_data(*elem))
                || !self.sole_loop_labeled_breaks(some.body, outer.body.hir_id)
            {
                return Err("labeled for loop".into());
            }
            let binder = self.unique_local(format!("baItem{}", head.hir_id.local_id.as_u32()));
            let mut item = binder.clone();
            let mut steps = Vec::new();
            let mut setup = Vec::new();
            let (source, _) = self.pipeline(source, false, &mut setup, &mut steps, &mut item)?;
            self.seal_positions(&source, &mut steps);
            self.bind_pattern(field.pat, &item, &mut steps)?;
            let previous = self.while_exit.replace((self.loop_depth + 2, None));
            let lowered = self.labeled(outer.body.hir_id, true, |this| this.expr(some.body));
            let exit = std::mem::replace(&mut self.while_exit, previous);
            let mut body = lowered?;
            if !steps.is_empty() {
                steps.push(body);
                body = block(&steps);
            }
            if let Some((_, Some(flag))) = exit {
                setup.push(format!("let {flag}: bool = false"));
                body = block(&[body, format!("if {flag} {{ break }}")]);
            }
            setup.push(format!("for {binder} in {source} {body}"));
            return Ok(block(&setup));
        }
        if for_label.is_none()
            && let Some(code) = self.separated_ascii_loop(head, source, scrutinee, field.pat, some.body)?
        {
            return Ok(code);
        }
        if let Some(code) = self.io_bytes_loop(head, source, field.pat, some.body)? {
            return Ok(code);
        }
        if let Some(code) = self.reader_lines_loop(head, source, field.pat, some.body)? {
            return Ok(code);
        }
        if let Some(code) = self.local_chunk_zip(head.hir_id, source, field.pat, some.body)? {
            return Ok(code);
        }
        if let Some(code) = self.mutable_projected_for_loop(head, source, field.pat, some.body)? {
            return Ok(code);
        }
        let binder = self.unique_local(format!("baItem{}", head.hir_id.local_id.as_u32()));
        let mut item = binder.clone();
        let mut steps = Vec::new();
        let mut setup = Vec::new();
        if self.program.types.boxed_integer_iterator(self.check.expr_ty(source)).is_some()
            && self.check.expr_ty(source) == self.check.expr_ty(head)
        {
            let cursor = self.unique_local("baBounds".into());
            let lo = self.unique_local("baLow".into());
            let hi = self.unique_local("baHigh".into());
            let current = self.unique_local("baCurrent".into());
            setup.push(format!("let {cursor} = {}", self.expr(source)?));
            setup.push(format!("let {lo} = {cursor}.0"));
            setup.push(format!("let {hi} = {cursor}.1"));
            // Advance before the body, including when it continues early.
            let back = block(&[format!("{hi} = {hi} - 1"), hi.clone()]);
            let front = block(&[
                format!("let {current} = {lo}"),
                format!("{lo} = {lo} + 1"),
                current,
            ]);
            steps.push(format!("let {binder} = if {cursor}.2 {back} else {front}"));
            self.bind_pattern(field.pat, &binder, &mut steps)?;
            steps.push(self.loop_body(head.hir_id, false, some.body)?);
            setup.push(format!("while {lo} < {hi} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let Some(pending) = self.full_vec_drain(source, &mut setup)? {
            if !matches!(
                field.pat.kind,
                PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, _, _, None)
                    | PatKind::Wild
            ) {
                return Err("Vec::drain requires a by-value binding".into());
            }
            steps.push(format!("let {binder} = {}", Self::pop_nonempty(&pending)));
            self.bind_pattern(field.pat, &binder, &mut steps)?;
            steps.push(self.loop_body(head.hir_id, false, some.body)?);
            setup.push(format!("while !{pending}.is_empty() {}", block(&steps)));
            return Ok(block(&setup));
        }
        // Tiny monomorphic index ranges are exact straight-line repetition
        // when no control edge can leave the loop early. This exposes fixed
        // chunk lanes as literal places without changing effect order.
        if let Some((start, end)) = self.const_exclusive_usize_range(source)
            && start <= end
            && end - start <= 8
            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.pat.kind
            && self.check.instantiate(self.check.node_type(key)) == self.tcx.types.usize
            && self.uses_mutable_array_chunk_index(some.body, key)
            && Self::loop_control_free(some.body)
        {
            let mut unrolled = Vec::new();
            for value in start..end {
                let old = self.bindings.insert(key, format!("{value}u64"));
                let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                if let Some(old) = old {
                    self.bindings.insert(key, old);
                } else {
                    self.bindings.remove(&key);
                }
                unrolled.push(lowered?);
            }
            return Ok(block(&unrolled));
        }
        // A Blood mut iterator keeps the array borrowed, preventing an
        // immediate clone of its enclosing payload. Index scalar fields
        // directly so every store can commit before the next expression.
        if let Some(store) = self.payload_stores.get(&source.hir_id).cloned() {
            let (iter, limit) = match source.kind {
                E::MethodCall(_, iter, [limit], _) if self.iterator_method(source, "take") => {
                    (iter, Some(limit))
                }
                _ => (source, None),
            };
            let E::MethodCall(_, array, [], _) = iter.kind else {
                return Err("payload iterator".into());
            };
            if !self
                .check
                .type_dependent_def_id(iter.hir_id)
                .is_some_and(|method| self.inherent_slice_method(method, &["iter_mut"]))
            {
                return Err("payload iterator".into());
            }
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.pat.kind else {
                return Err("payload iteration binding".into());
            };
            let mut scan = PayloadUses::new(self, key);
            scan.visit_expr(some.body);
            if scan.violation {
                return Err("unsafe payload iteration alias".into());
            }
            for site in scan.writes {
                self.payload_stores.insert(site, store.clone());
            }
            let array = self
                .exclusive_place(array, &mut setup)?
                .ok_or("payload array")?;
            let len = self.unique_local(format!("baLength{}", head.hir_id.local_id.as_u32()));
            setup.push(format!("let {len}: u64 = {array}.len()"));
            if let Some(limit) = limit {
                let count = self.unique_local(format!("baLimit{}", head.hir_id.local_id.as_u32()));
                setup.push(format!("let {count}: u64 = {}", self.expr(limit)?));
                setup.push(format!("if {count} < {len} {{ {len} = {count} }}"));
            }
            self.bindings.insert(key, format!("{array}[{binder}]"));
            let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
            setup.push(format!("for {binder} in 0..{len} {body}"));
            return Ok(block(&setup));
        }
        // A mutable subslice alias iterates as an indexed write-through
        // scan of its owner. Blood does not accept a ranged slice itself as
        // a mutable iteration place.
        let alias_source = match source.kind {
            E::MethodCall(segment, receiver, [], _)
                if segment.ident.as_str() == "iter_mut"
                    && self
                        .check
                        .type_dependent_def_id(source.hir_id)
                        .is_some_and(|id| self.tcx.crate_name(id.krate).as_str() == "core") =>
            {
                receiver
            }
            _ => source,
        };
        if matches!(alias_source.kind, E::Path(_))
            && let Some(alias) = self.mutable_range_alias(alias_source)
        {
            let suffix = head.hir_id.local_id.as_u32();
            let total = self.unique_local(format!("baAliasIterLen{suffix}"));
            let at = self.unique_local(format!("baAliasIterAt{suffix}"));
            let current = self.unique_local(format!("baAliasIterIndex{suffix}"));
            setup.push(format!(
                "let {total}: u64 = {} - {}",
                alias.end, alias.start
            ));
            setup.push(format!("let {at}: u64 = 0"));
            steps.push(format!("let {current}: u64 = {at}"));
            steps.push(format!("{at} = {at} + 1"));
            let PatKind::Binding(_, key, _, None) = field.pat.kind else {
                return Err("mutable alias iteration binding".into());
            };
            if !matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                return Err("mutable alias iteration binding".into());
            }
            let access = if alias.start == "0u64" {
                format!("{}[{current}]", alias.base)
            } else {
                format!("{}[{} + {current}]", alias.base, alias.start)
            };
            let old = self.bindings.insert(key, access);
            let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
            if let Some(old) = old {
                self.bindings.insert(key, old);
            } else {
                self.bindings.remove(&key);
            }
            steps.push(lowered?);
            setup.push(format!("while {at} < {total} {}", block(&steps)));
            return Ok(block(&setup));
        }
        // `for x in owner[a..b].iter_mut()` is an indexed write-through scan
        // of the original owner. Bounds are evaluated and checked once at
        // iterator construction, matching slice indexing panic behavior.
        if let E::MethodCall(_, receiver, [], _) = source.kind
            && let Some(id) = self.check.type_dependent_def_id(source.hir_id)
            && self.tcx.item_name(id).as_str() == "iter_mut"
            && self.tcx.crate_name(id.krate).as_str() == "core"
        {
            let mut range_setup = Vec::new();
            if !self.place_root(receiver).is_some_and(|root| self.mutable_array_views.contains_key(&root))
                && let Some((base_place, start, end)) =
                self.subslice_dest(receiver, &mut range_setup)?
            {
                setup.extend(range_setup);
                let suffix = head.hir_id.local_id.as_u32();
                let total = self.unique_local(format!("baRangeIterLen{suffix}"));
                let at = self.unique_local(format!("baRangeIterAt{suffix}"));
                let current = self.unique_local(format!("baRangeIterIndex{suffix}"));
                setup.push(format!("let {total}: u64 = {end} - {start}"));
                setup.push(format!("let {at}: u64 = 0"));
                steps.push(format!("let {current}: u64 = {at}"));
                steps.push(format!("{at} = {at} + 1"));
                let PatKind::Binding(_, key, _, None) = field.pat.kind else {
                    return Err("mutable range iteration binding".into());
                };
                if !matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return Err("mutable range iteration binding".into());
                }
                let access = if start == "0u64" {
                    format!("{base_place}[{current}]")
                } else {
                    format!("{base_place}[{start} + {current}]")
                };
                let old = self.bindings.insert(key, access);
                let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                if let Some(old) = old {
                    self.bindings.insert(key, old);
                } else {
                    self.bindings.remove(&key);
                }
                steps.push(lowered?);
                setup.push(format!("while {at} < {total} {}", block(&steps)));
                return Ok(block(&setup));
            }
        }
        // Iterators over the two symbolic halves produced by destructuring
        // as_chunks_mut. They are disjoint write-through windows over one
        // owner; iteration positions are computed rather than materialized.
        let mut symbolic_iter = source;
        let mut symbolic_enumerate = false;
        if let E::MethodCall(_, inner, [], _) = symbolic_iter.kind
            && let Some(id) = self.check.type_dependent_def_id(symbolic_iter.hir_id)
            && self.tcx.item_name(id).as_str() == "enumerate"
        {
            symbolic_enumerate = true;
            symbolic_iter = inner;
        }
        if let E::MethodCall(_, receiver, [], _) = symbolic_iter.kind
            && let Some(id) = self.check.type_dependent_def_id(symbolic_iter.hir_id)
            && self.tcx.item_name(id).as_str() == "iter_mut"
            && self.tcx.crate_name(id.krate).as_str() == "core"
        {
            let array_view = self.mutable_array_view(receiver, &mut setup)?;
            let tail_view = self.mutable_tail_view(receiver);
            if array_view.is_some() || tail_view.is_some() {
                let view = array_view.clone().or(tail_view.clone()).unwrap();
                let suffix = head.hir_id.local_id.as_u32();
                let total = self.unique_local(format!("baMutViewLen{suffix}"));
                let at = self.unique_local(format!("baMutViewAt{suffix}"));
                let current = self.unique_local(format!("baMutViewIndex{suffix}"));
                let width = view.width;
                let length = view.length(tail_view.is_some());
                setup.push(format!("let {total}: u64 = {length}"));
                setup.push(format!("let {at}: u64 = 0"));
                steps.push(format!("let {current}: u64 = {at}"));
                steps.push(format!("{at} = {at} + 1"));
                let (index_pat, item_pat) = if symbolic_enumerate {
                    let PatKind::Tuple([index_pat, item_pat], dots) = field.pat.kind else {
                        return Err("mutable view pattern".into());
                    };
                    if dots.as_opt_usize().is_some() {
                        return Err("mutable view pattern".into());
                    }
                    (Some(index_pat), item_pat)
                } else {
                    (None, field.pat)
                };
                if let Some(index_pat) = index_pat {
                    self.bind_pattern(index_pat, &current, &mut steps)?;
                }
                let PatKind::Binding(_, key, _, None) = item_pat.kind else {
                    return Err("mutable view binding".into());
                };
                if !matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return Err("mutable view binding".into());
                }
                let mut old_binding = None;
                if let Some(view) = array_view {
                    self.mutable_array_chunks.insert(
                        key,
                        crate::lower::MutableArrayChunk {
                            source: view.source,
                            width,
                            at: current.clone(),
                            offset: view.offset,
                        },
                    );
                } else if let Some(view) = tail_view {
                    let start = view.offset.as_deref().unwrap_or("0u64");
                    let access = format!("{}[{start} + ({} - {total}) + {current}]", view.source, view.len);
                    old_binding = Some(self.bindings.insert(key, access));
                }
                let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                self.mutable_array_chunks.remove(&key);
                if let Some(old) = old_binding {
                    if let Some(old) = old {
                        self.bindings.insert(key, old);
                    } else {
                        self.bindings.remove(&key);
                    }
                }
                steps.push(lowered?);
                setup.push(format!("while {at} < {total} {}", block(&steps)));
                return Ok(block(&setup));
            }
        }
        // Exact chunks use symbolic write-through windows. Partial chunks
        // need a slice view of the actual (possibly shorter) final window.
        let mut chunks_source = source;
        if let Some(key) = self.expr_local(source)
            && let Some(&init) = self.lazy_iterators.get(&key)
            && self.direct_mutable_exact_chunks_parts(init).is_some()
        {
            self.lazy_iterators.remove(&key);
            chunks_source = init;
        }
        let mut zipped_chunks = None;
        if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let Some(left_id) = self.check.type_dependent_def_id(left.hir_id)
            && self.inherent_slice_method(left_id, &["chunks_exact_mut"])
            && let PatKind::Tuple([first, second], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
        {
            zipped_chunks = Some((first, second, right));
            chunks_source = left;
        }
        let mut enumerated_chunks = false;
        if let E::MethodCall(_, inner, [], _) = chunks_source.kind
            && self.iterator_method(chunks_source, "enumerate")
        {
            enumerated_chunks = true;
            chunks_source = inner;
        }
        let mut chunk_take = None;
        if let E::MethodCall(_, inner, [limit], _) = chunks_source.kind
            && self.iterator_method(chunks_source, "take")
        {
            chunk_take = Some(limit);
            chunks_source = inner;
        }
        if let E::MethodCall(_, base, [width], _) = chunks_source.kind
            && let Some(id) = self.check.type_dependent_def_id(chunks_source.hir_id)
            && self.inherent_slice_method(id, &["chunks_exact_mut", "chunks_mut"])
        {
            let partial = self.tcx.item_name(id).as_str() == "chunks_mut";
            let suffix = head.hir_id.local_id.as_u32();
            let Some((chunk, total, bounded)) =
                self.mutable_chunk_setup(base, width, partial, suffix, &mut setup)?
            else {
                return Err("mutable exact chunks payload".into());
            };
            let current = &chunk.at;
            let at = self.unique_local(format!("baExactChunksAt{suffix}"));
            if let Some(limit) = chunk_take {
                let taken = self.unique_local(format!("baExactChunksTake{suffix}"));
                setup.push(format!("let {taken}: u64 = {}", self.expr(limit)?));
                setup.push(format!(
                    "{total} = if {taken} < {total} {{ {taken} }} else {{ {total} }}"
                ));
            }
            setup.push(format!("let {at}: u64 = 0"));
            steps.push(format!("let {current}: u64 = {at}"));
            steps.push(format!("{at} = {at} + 1"));

            // The right-hand iterator is constructed after the mutable
            // chunks. Both exact iterators discard their own remainder.
            if let Some((target, input, right)) = zipped_chunks {
                let reversed = self.iterator_method(right, "rev");
                let chunks = match right.kind {
                    E::MethodCall(_, inner, [], _) if reversed => inner,
                    _ => right,
                };
                if let Some((other_base, other_width, _)) = self.direct_mutable_exact_chunks_parts(chunks) {
                    let PatKind::Binding(hir::BindingMode::NONE, left_key, _, None) = target.kind else {
                        return Err("mutable chunk zip binding".into());
                    };
                    let PatKind::Binding(hir::BindingMode::NONE, right_key, _, None) = input.kind else {
                        return Err("mutable chunk zip binding".into());
                    };
                    let (right_chunk, count, _) = self.mutable_chunk_setup(
                        other_base, other_width, false, chunks.hir_id.local_id.as_u32(), &mut setup,
                    )?.ok_or("mutable chunk zip payload")?;
                    // Rust proves the loans disjoint. Only use offsets from
                    // checked windows, so neither owner is borrowed twice.
                    if chunk.window.is_none() || right_chunk.window.is_none() {
                        return Err("mutable chunk zip windows".into());
                    }
                    let limit = self.zip_length(source, &total, &count, None, &mut setup)?;
                    // Reverse from the original right count, before zip truncation.
                    let index = if reversed { format!("{count} - 1 - {current}") } else { current.clone() };
                    steps.push(format!("let {}: u64 = {index}", right_chunk.at));
                    self.mutable_range_aliases.insert(left_key, chunk.exact_window());
                    self.mutable_range_aliases.insert(right_key, right_chunk.exact_window());
                    let body = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                    self.mutable_range_aliases.remove(&left_key);
                    self.mutable_range_aliases.remove(&right_key);
                    steps.push(body?);
                    setup.push(format!("while {at} < {limit} {}", block(&steps)));
                    return Ok(block(&setup));
                }
            }
            let (index_pat, chunk_pat) = if let Some((target, input, right)) = zipped_chunks {
                let mut right_steps = Vec::new();
                let mut right_item = current.clone();
                let (other, _) = self.pipeline_mode(
                    right,
                    true,
                    &mut setup,
                    &mut right_steps,
                    &mut right_item,
                    true,
                )?;
                let other = self
                    .active_positional(&other, &mut right_steps)
                    .ok_or("chunk zip source")?;
                let limit = self.zip_length(source, &total, &other.len, None, &mut setup)?;
                setup.push(format!("{total} = {limit}"));
                steps.extend(right_steps);
                self.bind_pattern(input, &right_item, &mut steps)?;
                (None, target)
            } else if enumerated_chunks {
                let PatKind::Tuple([index_pat, chunk_pat], dots) = field.pat.kind else {
                    return Err("mutable exact chunks pattern".into());
                };
                if dots.as_opt_usize().is_some() {
                    return Err("mutable exact chunks pattern".into());
                }
                (Some(index_pat), chunk_pat)
            } else {
                (None, field.pat)
            };
            let PatKind::Binding(_, key, _, None) = chunk_pat.kind else {
                return Err("mutable exact chunks binding".into());
            };
            if !matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                return Err("mutable exact chunks binding".into());
            }
            if let Some(index_pat) = index_pat {
                self.bind_pattern(index_pat, current, &mut steps)?;
            }
            let lowered = if partial || bounded || zipped_chunks.is_some() {
                // A returned view retains the mutable loan in Blood. A local
                // slice expression alone would create a read-only borrow.
                if !matches!(chunk_pat.kind, PatKind::Binding(hir::BindingMode::NONE, ..)) {
                    return Err("rebound mutable chunk".into());
                }
                self.mutable_chunk_view(&chunk, &binder, suffix, &mut steps);
                self.bindings.insert(key, binder.clone());
                let body = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                self.bindings.remove(&key);
                body
            } else {
                self.mutable_slice_chunks.insert(key, chunk);
                let body = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                self.mutable_slice_chunks.remove(&key);
                body
            };
            steps.push(lowered?);
            setup.push(format!("while {at} < {total} {}", block(&steps)));
            return Ok(block(&setup));
        }
        // Destructured mutable chunks bind scalar write-through places in the
        // original slice; a chunk bound to one name is handled below. The
        // loop captures the iteration index before
        // advancing so `continue` still moves to the next chunk exactly once.
        let mut mutable_chunk_source = source;
        if let E::MethodCall(_, inner, [], _) = source.kind
            && let Some(iter_id) = self.check.type_dependent_def_id(source.hir_id)
            && self.tcx.item_name(iter_id).as_str() == "iter_mut"
            && self.tcx.crate_name(iter_id.krate).as_str() == "core"
        {
            mutable_chunk_source = inner;
        }
        if matches!(field.pat.kind, PatKind::Slice(..))
            && let E::Field(as_chunks, index) = mutable_chunk_source.kind
            && index.as_str() == "0"
            && let E::MethodCall(_, base, [], _) = as_chunks.kind
            && let Some(id) = self.check.type_dependent_def_id(as_chunks.hir_id)
            && self.tcx.item_name(id).as_str() == "as_chunks_mut"
            && self.tcx.crate_name(id.krate).as_str() == "core"
            && let ty::Slice(item) = self.check.expr_ty(mutable_chunk_source).peel_refs().kind()
            && let ty::Array(elem, len) = item.kind()
            && (elem.is_numeric() && !wide_int(*elem) || elem.is_bool() || elem.is_char())
            && let Some(count) = crate::types::array_len(self.tcx, *len)
            && count <= 64
        {
            let mut place_setup = Vec::new();
            let Some(source_place) = self.exclusive_place(base, &mut place_setup)? else {
                return Err("mutable array chunks place".into());
            };
            if !place_setup.is_empty() || self.contains_partial_slice(base) {
                return Err("computed mutable array chunks place".into());
            }
            let suffix = head.hir_id.local_id.as_u32();
            let total = self.unique_local(format!("baMutChunksLen{suffix}"));
            let at = self.unique_local(format!("baMutChunksAt{suffix}"));
            let current = self.unique_local(format!("baMutChunkIndex{suffix}"));
            setup.push(format!("let {total}: u64 = {source_place}.len() / {count}"));
            setup.push(format!("let {at}: u64 = 0"));
            steps.push(format!("let {current}: u64 = {at}"));
            steps.push(format!("{at} = {at} + 1"));

            let mut saved_bindings = Vec::new();
            let mut bound = false;
            match field.pat.kind {
                PatKind::Slice(elements, None, [])
                    if u64::try_from(elements.len()).ok() == Some(count)
                        && elements.iter().all(|element| {
                            matches!(element.kind, PatKind::Binding(_, key, _, None)
                            if matches!(
                                self.check.instantiate(self.check.node_type(key)).kind(),
                                ty::Ref(_, _, hir::Mutability::Mut)
                            ))
                        }) =>
                {
                    for (offset, element) in elements.iter().enumerate() {
                        let PatKind::Binding(_, key, _, None) = element.kind else {
                            unreachable!()
                        };
                        let access = if offset == 0 {
                            format!("{source_place}[{current} * {count}]")
                        } else {
                            format!("{source_place}[{current} * {count} + {offset}]")
                        };
                        saved_bindings.push((key, self.bindings.insert(key, access)));
                    }
                    bound = true;
                }
                _ => {}
            }
            if !bound {
                return Err("mutable array chunk pattern".into());
            }
            let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
            for (key, old) in saved_bindings {
                if let Some(old) = old {
                    self.bindings.insert(key, old);
                } else {
                    self.bindings.remove(&key);
                }
            }
            steps.push(lowered?);
            setup.push(format!("while {at} < {total} {}", block(&steps)));
            return Ok(block(&setup));
        }
        // for chunk in base.as_chunks::<N>().0 iterates the floor(len/N)
        // leading arrays. The chunk is copied elementwise in order before
        // the body, exactly the read a shared reference would observe; the
        // remainder elements are never visited, matching as_chunks.
        if let E::Field(as_chunks, index) = source.kind
            && index.as_str() == "0"
            && let E::MethodCall(_, base, [], _) = as_chunks.kind
            && let Some(id) = self.check.type_dependent_def_id(as_chunks.hir_id)
            && self.inherent_slice_method(id, &["as_chunks"])
            && let base_ty = self.check.expr_ty(base).peel_refs()
            && (matches!(base_ty.kind(), ty::Slice(_) | ty::Array(..))
                || base_ty.ty_adt_def().is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            && let ty::Slice(item) = self.check.expr_ty(source).peel_refs().kind()
            && let ty::Array(elem, len) = item.kind()
            && !wide_int(*elem)
            && (elem.is_numeric()
                || elem.is_bool()
                || elem.is_char()
                || self.closed_copy(*elem))
            && let Some(count) = crate::types::array_len(self.tcx, *len)
            && count > 0
            && (count <= 64 || (!elem.is_char() && scalar_default(*elem).is_some()))
        {
            let suffix = head.hir_id.local_id.as_u32();
            let src = self.unique_local(format!("baChunksSrc{suffix}"));
            let total = self.unique_local(format!("baChunksLen{suffix}"));
            let at = self.unique_local(format!("baChunksAt{suffix}"));
            let array_ty = self.ty(*item)?;
            setup.push(format!("let {src} = {}", self.expr(base)?));
            setup.push(format!("let {total}: u64 = {src}.len() / {count}"));
            setup.push(format!("let {at}: u64 = 0"));
            if count > 64
                && let Some(default) = scalar_default(*elem)
            {
                let copy = self.unique_local(format!("baChunkCopy{suffix}"));
                steps.push(format!("let {binder}: {array_ty} = [{default}; {count}]"));
                steps.push(format!(
                    "for {copy} in 0u64..{count}u64 {{ {binder}[{copy}] = {src}[{at} * {count} + {copy}].clone() }}"
                ));
            } else {
                let elements: Vec<String> = (0..count)
                    .map(|i| format!("{src}[{at} * {count} + {i}].clone()"))
                    .collect();
                steps.push(format!(
                    "let {binder}: {array_ty} = [{}]",
                    elements.join(", ")
                ));
            }
            // Advance before the body so continue cannot skip the update.
            steps.push(format!("{at} = {at} + 1"));
            self.bind_pattern(field.pat, &binder, &mut steps)?;
            let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
            steps.push(body);
            setup.push(format!("while {at} < {total} {}", block(&steps)));
            return Ok(block(&setup));
        }
        // for pixel in base.as_chunks_mut::<N>().0 (or .0.iter_mut()) runs the
        // body on a copy of each chunk. The chunks are disjoint plain data, so
        // a `defer` that stores the copy back on every exit is exact. The body
        // must not touch the owner: it would read the state before the store.
        let mut_chunks_field = match source.kind {
            E::Field(inner, index) if index.as_str() == "0" => Some((source, inner)),
            E::MethodCall(_, inner, [], _) => {
                let iterated = matches!(inner.kind, E::Field(_, index) if index.as_str() == "0")
                    && self
                        .check
                        .type_dependent_def_id(source.hir_id)
                        .is_some_and(|id| {
                            self.tcx.item_name(id).as_str() == "iter_mut"
                                && self.tcx.crate_name(id.krate).as_str() == "core"
                                && self.tcx.trait_of_assoc(id).is_none()
                        });
                if iterated {
                    let E::Field(field, _) = inner.kind else {
                        unreachable!()
                    };
                    Some((inner, field))
                } else {
                    None
                }
            }
            _ => None,
        };
        if let Some((field_expr, as_chunks)) = mut_chunks_field
            && let E::MethodCall(_, base, [], _) = as_chunks.kind
            && let Some(id) = self.check.type_dependent_def_id(as_chunks.hir_id)
            && self.tcx.item_name(id).as_str() == "as_chunks_mut"
            && self.tcx.crate_name(id.krate).as_str() == "core"
            && let ty::Slice(item) = self.check.expr_ty(field_expr).peel_refs().kind()
            && let ty::Array(elem, len) = item.kind()
            && !wide_int(*elem)
            && (elem.is_numeric()
                || elem.is_bool()
                || elem.is_char()
                || self.closed_copy(*elem))
            && let Some(count) = crate::types::array_len(self.tcx, *len)
            && count <= 64
        {
            // The write-back needs the loop variable intact: only a plain
            // binding pattern can carry the mutations.
            let mut loop_pat = some.pat;
            let PatKind::Struct(_, [field], _) = loop_pat.kind else {
                return Err("for pattern".into());
            };
            loop_pat = field.pat;
            while let PatKind::Ref(inner, ..) = loop_pat.kind {
                loop_pat = inner;
            }
            let PatKind::Binding(_, loop_key, _, None) = loop_pat.kind else {
                return Err("as_chunks_mut destructuring pattern".into());
            };
            let Some(root) = self.place_root(base) else {
                return Err("as_chunks_mut receiver".into());
            };
            {
                struct UseScan<'a, 'b, 'tcx> {
                    lower: &'a Lower<'b, 'tcx>,
                    key: hir::HirId,
                    found: bool,
                }
                impl<'tcx> intravisit::Visitor<'tcx> for UseScan<'_, '_, 'tcx> {
                    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                        if let E::Path(ref path) = e.kind
                            && matches!(
                                self.lower.check.qpath_res(path, e.hir_id),
                                Res::Local(id) if id == self.key
                            )
                        {
                            self.found = true;
                        }
                        intravisit::walk_expr(self, e);
                    }
                }
                let mut scan = UseScan {
                    lower: self,
                    key: root,
                    found: false,
                };
                scan.visit_expr(some.body);
                if scan.found {
                    return Err("as_chunks_mut base reuse".into());
                }
            }
            let suffix = head.hir_id.local_id.as_u32();
            let total = self.unique_local(format!("baChunksMutLen{suffix}"));
            let next = self.unique_local(format!("baChunksMutNext{suffix}"));
            let at = self.unique_local(format!("baChunksMutAt{suffix}"));
            let array_ty = self.ty(*item)?;
            let (source, length, offset) = if let Some(key) = self.expr_local(base)
                && self.mutable_range_aliases.contains_key(&key)
            {
                self.mutable_array_chunk_owner(base)?.ok_or("as_chunks_mut receiver")?
            } else {
                let place = self.exclusive_place(base, &mut setup)?.ok_or("as_chunks_mut receiver")?;
                let len = format!("{place}.len()");
                (place, len, None)
            };
            let chunk = MutableArrayChunk { source, width: count as u64, at: at.clone(), offset };
            let elements: Vec<String> = (0..chunk.width).map(|i| chunk.lane(i)).collect();
            let stores: Vec<String> = (0..chunk.width)
                .map(|i| format!("{} = {binder}[{i}]", chunk.lane(i)))
                .collect();
            setup.push(format!("let {total}: u64 = {length} / {count}"));
            setup.push(format!("let {next}: u64 = 0"));
            steps.push(format!("let {at}: u64 = {next}"));
            steps.push(format!("{next} = {next} + 1"));
            steps.push(format!(
                "let {binder}: {array_ty} = [{}]",
                elements.join(", ")
            ));
            steps.push(format!("defer {}", block(&stores)));
            self.bindings.insert(loop_key, binder.clone());
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            setup.push(format!("while {next} < {total} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let E::MethodCall(_, range, args, _) = source.kind
            && let Some(id) = self.check.type_dependent_def_id(source.hir_id)
            && self
                .tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            && let ty::Adt(_, params) = self.check.expr_ty(range).kind()
            && let Some(element) = params.types().next()
            && let op = self.tcx.item_name(id)
            && (op.as_str() == "rev"
                || (op.as_str() == "step_by" && matches!(element.kind(), ty::Uint(_))))
            && let Some((start, end, inclusive)) = self.range_bounds(range, &mut setup)?
        {
            if !element.is_integral() {
                return Err("reverse range element".into());
            }
            // Advance before the body so continue cannot skip the update.
            let more = self.unique_local(format!("baMore{}", head.hir_id.local_id.as_u32()));
            let condition = if let [stride] = args {
                // Compare at the stride's full width. Narrow only when the
                // increment fits in the remaining distance.
                let step = self.stride(stride, &mut setup)?;
                let ty = self.ty(element)?;
                let distance = format!("({end} - {start})");
                let (distance, increment) = if ty == "u64" {
                    (distance, step.clone())
                } else {
                    (format!("{distance}.to_u64()"), format!("{step}.to_{ty}()"))
                };
                let cmp = if inclusive { "<=" } else { "<" };
                setup.push(format!("let {more} = {start} {cmp} {end}"));
                steps.push(format!("let {binder} = {start}"));
                steps.push(format!(
                    "if {step} {cmp} {distance} {{ {start} += {increment} }} else {{ {more} = false }}"
                ));
                more
            } else if inclusive {
                // Never decrement the smallest representable value.
                setup.push(format!("let {more} = {end} >= {start}"));
                steps.push(format!("let {binder} = {end}"));
                steps.push(format!(
                    "if {end} == {start} {{ {more} = false }} else {{ {end} -= 1 }}"
                ));
                more
            } else {
                steps.push(format!("{end} -= 1"));
                steps.push(format!("let {binder} = {end}"));
                format!("{end} > {start}")
            };
            self.bind_pattern(field.pat, &binder, &mut steps)?;
            let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
            steps.push(body);
            setup.push(format!("while {condition} {}", block(&steps)));
            return Ok(block(&setup));
        }
        // A reversed Enumerate over a slice keeps its original ordinals.
        // Reborrow the local slice until the loop exits, then allow writes
        // through the same mutable view. Step before break/continue.
        if let E::MethodCall(_, enumerate, [], _) = source.kind
            && self.iterator_method(source, "rev")
            && let E::MethodCall(_, iter, [], _) = enumerate.kind
            && self.iterator_method(enumerate, "enumerate")
            && let E::MethodCall(_, place, [], _) = iter.kind
            && let Some(method) = self.check.type_dependent_def_id(iter.hir_id)
            && self.inherent_slice_method(method, &["iter"])
            && self.expr_local(place).is_some()
            && crate::types::mutable_slice(self.check.expr_ty(place))
            && let ty::Slice(element) = self.check.expr_ty(place).peel_refs().kind()
            && element.is_primitive()
            && let PatKind::Tuple([index, item], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && let PatKind::Binding(hir::BindingMode::NONE, idx, _, None) = index.kind
            && let PatKind::Binding(hir::BindingMode::NONE, value, _, None) = item.kind
        {
            let place = self.expr(place)?;
            setup.push(format!("let {binder}: u64 = {place}.len()"));
            self.bindings.insert(idx, binder.clone());
            self.bindings.insert(value, format!("{place}[{binder}]"));
            steps.push(format!("{binder} -= 1"));
            steps.push(self.loop_body(head.hir_id, false, some.body)?);
            setup.push(format!("while {binder} > 0 {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let E::MethodCall(rev, inner, [], _) = source.kind
            && rev.ident.name.as_str() == "rev"
            && let E::MethodCall(iter, place, [], _) = inner.kind
            && iter.ident.name.as_str() == "iter_mut"
            && [source, inner].iter().all(|x| {
                self.check
                    .type_dependent_def_id(x.hir_id)
                    .is_some_and(|id| self.tcx.crate_name(id.krate).as_str() == "core")
            })
            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.pat.kind
            && let Some(place) = self.exclusive_place(place, &mut setup)?
        {
            let index = self.unique_local(format!("baIndex{}", source.hir_id.local_id.as_u32()));
            setup.push(format!("let {index}: u64 = {place}.len()"));
            self.bindings.insert(key, format!("{place}[{index}]"));
            // Step first, so continue cannot repeat an element.
            let body = [format!("{index} -= 1"), self.expr(some.body)?];
            setup.push(format!("while {index} > 0 {}", block(&body)));
            return Ok(block(&setup));
        }
        // for (i, word) in place.iter_mut().enumerate() writes through each
        // element with its index. The index is the blood loop variable, so
        // continue cannot repeat or skip an element, and len is read once
        // before the loop, exactly the borrow Rust holds for the iteration.
        let mut scope = None;
        let mut enumerated = source;
        let mut limits = Vec::new();
        while let E::MethodCall(_, inner, [count], _) = enumerated.kind {
            let skip = self.iterator_method(enumerated, "skip");
            if !skip && !self.iterator_method(enumerated, "take") {
                break;
            }
            limits.push((skip, count));
            enumerated = inner;
        }
        if let E::MethodCall(_, inner, [], _) = enumerated.kind
            && self.iterator_method(enumerated, "enumerate")
            && let E::MethodCall(_, place, [], _) = inner.kind
            && let Some(id) = self.check.type_dependent_def_id(inner.hir_id)
            && self.inherent_slice_method(id, &["iter_mut"])
            && let ty = self.check.expr_ty(place).peel_refs()
            && (ty.is_array()
                || ty.is_slice()
                || ty
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            && let PatKind::Tuple([index_pat, value], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && (matches!(index_pat.kind, PatKind::Wild)
                || matches!(index_pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)))
            && let Some(place) = match self.exclusive_place(place, &mut setup)? {
                Some(place) => Some(place),
                None if limits.is_empty()
                    && let Some((view, borrow)) = self.projected_enumeration(place, value, some.body, setup.len())? =>
                {
                    scope = Some(borrow);
                    Some(view)
                }
                None => self.projected_slice_place(place, &mut setup)?,
            }
        {
            let len = self.unique_local(format!("baEnumLen{}", source.hir_id.local_id.as_u32()));
            setup.push(format!("let {len}: u64 = {place}.len()"));
            // Enumerate precedes every adapter, so indices remain absolute.
            // Evaluate counts once in receiver order, even on an empty slice.
            // Clamp before adding to avoid overflow at usize::MAX.
            let mut start = "0".to_owned();
            for (skip, count) in limits.into_iter().rev() {
                let n = count.hir_id.local_id.as_u32();
                let limit = self.unique_local(format!("baEnumLimit{n}"));
                setup.push(format!("let {limit}: u64 = {}", self.expr(count)?));
                if skip {
                    let next = self.unique_local(format!("baEnumStart{n}"));
                    setup.push(format!(
                        "let {next}: u64 = if {limit} < {len} - {start} {{ {start} + {limit} }} else {{ {len} }}"
                    ));
                    start = next;
                } else {
                    setup.push(format!(
                        "if {limit} < {len} - {start} {{ {len} = {start} + {limit} }}"
                    ));
                }
            }
            if let PatKind::Binding(_, index_key, _, None) = index_pat.kind {
                self.bindings.insert(index_key, binder.clone());
            }
            self.bind_pattern(value, &format!("{place}[{binder}]"), &mut steps)?;
            steps.push(self.expr(some.body)?);
            setup.push(format!("for {binder} in {start}..{len} {}", block(&steps)));
            if let Some(scope) = scope { scope.finish(&mut setup); }
            return Ok(block(&setup));
        }
        // A proven tuple iterator has no effects between successive slice
        // accesses. Evaluate each slice once in tuple order and bind the
        // dereferenced items to their actual storage until the shortest ends.
        if let E::Call(callee, [tuple]) = source.kind
            && matches!(callee.kind, E::Path(_))
            && let E::Tup(parts) = tuple.kind
            && let ty::FnDef(id, args) = *self.check.expr_ty(callee).kind()
            && let PatKind::Tuple(bindings, dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && parts.len() == bindings.len()
            && parts.iter().zip(bindings).all(|(input, pat)| {
                matches!((self.check.expr_ty(input).kind(), self.check.pat_ty(pat).kind()),
                    (ty::Ref(_, slice, access), ty::Ref(_, item, mode)) if access == mode
                        && matches!(slice.kind(), ty::Slice(t) if t == item && t.is_integral() && !wide_int(*t)))
            })
            && self.prove_slice_zip(
                id, args.skip_binder(), self.check.expr_ty(source), parts.len(),
            ).is_some()
        {
            let mut length: Option<String> = None;
            let mut scope = None;
            for (input, pat) in parts.iter().zip(bindings) {
                let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = pat.kind else {
                    return Err("slice zip binding".into());
                };
                if !self.zip_item_dereferenced(key, some.body) {
                    return Err("escaping tuple iterator item".into());
                }
                let place = if let Some((place, continuation)) =
                    self.projected_zip_slice(input, bindings, some.body, &mut setup)?
                {
                    if continuation.is_some() {
                        if input.hir_id != parts.last().unwrap().hir_id {
                            return Err("projected zip order".into());
                        }
                        scope = continuation;
                    }
                    place
                } else if crate::types::mutable_slice(self.check.expr_ty(input)) {
                    let E::MethodCall(_, receiver, [], _) = input.kind else {
                        return Err("slice zip mutable input".into());
                    };
                    let method = self.check.type_dependent_def_id(input.hir_id)
                        .ok_or("slice zip method")?;
                    let (implementation, site) =
                        self.resolved(method, self.check.node_args(input.hir_id));
                    let owner = self.exclusive_place(receiver, &mut setup)?
                        .ok_or("slice zip owner")?;
                    self.mir_mut_slice_place(implementation, site, owner)?
                } else {
                    let temp = self.unique_local(format!("baZipView{}", input.hir_id.local_id.as_u32()));
                    setup.push(format!("let {temp} = {}", self.expr(input)?));
                    temp
                };
                self.bindings.insert(key, format!("{place}[{binder}]"));
                let next = format!("{place}.len()");
                length = Some(match length {
                    Some(previous) => self.zip_length(input, &previous, &next, None, &mut setup)?,
                    None => next,
                });
            }
            let len = length.ok_or("empty slice zip")?;
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
            if let Some(scope) = scope { scope.finish(&mut setup); }
            return Ok(block(&setup));
        }

        // zip with one mutable fixed-size-chunk side. The mutable target is
        // not materialized: element writes go straight to the original slice
        // at the zip ordinal, while the other side must be an indexed source
        // without per-item adapter work.
        let mut zip_source = source;
        // A chain stored in a local is the same iterator: resolving the
        // binding does not change evaluation order because the adapters are
        // effect-free constructors already validated when the local was tied.
        let mut zip_head_lazy = None;
        if let E::Path(ref path) = source.kind
            && let Res::Local(key) = self.check.qpath_res(path, source.hir_id)
            && let Some(&init) = self.lazy_iterators.get(&key)
        {
            zip_source = init;
            zip_head_lazy = Some(key);
        }
        let mut zip_take = None;
        if let E::MethodCall(_, inner, [limit], _) = source.kind
            && let Some(take_id) = self.check.type_dependent_def_id(source.hir_id)
            && self.tcx.item_name(take_id).as_str() == "take"
            && self
                .tcx
                .trait_of_assoc(take_id)
                .is_some_and(|tr| self.tcx.is_lang_item(tr, crate::LangItem::Iterator))
            && matches!(limit.kind, E::Lit(_) | E::Path(_))
            && self.repeatable_index(limit)
            && matches!(inner.kind, E::MethodCall(..))
        {
            zip_source = inner;
            zip_take = Some(limit);
        }
        // Pure slice iterators on the left have no observable final
        // poll. Advance the borrowed iterator on the right only after
        // every left operand has yielded an element.
        let mut places = Vec::new();
        let cursor_zip = if let E::MethodCall(_, left, [right], _) = source.kind
            && self.iterator_method(source, "zip")
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cursor) = right.kind
            && let ty::Param(param) = self.check.expr_ty(cursor).kind()
            && self.expr_local(cursor).is_some()
            && self.check.expr_adjustments(right).is_empty()
            && let Some(next) = self.tcx.lang_items().get(crate::LangItem::IteratorNext)
            && let Some(owner) = self.bound_trait(next, self.check.expr_ty(cursor))
            && self.caller_param_has_trait(param.index, owner)
            && let PatKind::Tuple([outputs, input], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = input.kind
            && self.closed_copy(self.check.pat_ty(input))
            && self.slice_zip_places(left, outputs, &mut places)
        {
            let witness = self.iterator_next_witness(owner, next);
            let state = self.expr(cursor)?;
            let value = self.local_name(key);
            steps.push(format!(
                "let {value} = match move {witness}.next(mut {state}) {{ .Some(x) => x, .None => break }}"
            ));
            true
        } else {
            places.clear();
            false
        };
        if cursor_zip || self.slice_zip_places(zip_source, field.pat, &mut places) && places.len() > 2 {
            if let Some(key) = zip_head_lazy {
                self.lazy_iterators.remove(&key);
            }
            let mut length = zip_take.map(|limit| self.expr(limit)).transpose()?;
            for (key, expr) in places {
                let place = self.expr(expr)?;
                self.bindings.insert(key, format!("{place}[{binder}]"));
                let next = format!("{place}.len()");
                length = Some(match length {
                    Some(previous) => self.zip_length(expr, &previous, &next, None, &mut setup)?,
                    None => next,
                });
            }
            let len = length.ok_or("empty zip")?;
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
            return Ok(block(&setup));
        }
        let mut zip_leaves = Vec::new();
        if self.nested_zip_leaves(zip_source, field.pat, &mut zip_leaves)
            && zip_leaves.len() > 2
            && zip_leaves.iter().filter(|(mutable, _, _, _)| *mutable).count() == 1
        {
            if let Some(key) = zip_head_lazy {
                self.lazy_iterators.remove(&key);
            }
            let mut length: Option<String> = None;
            for (mutable, leaf_source, leaf_pat, lazy_key) in zip_leaves {
                if mutable {
                    let mut leaf_expr = leaf_source;
                    if let Some(lazy_key) = lazy_key
                        && let Some(&init) = self.lazy_iterators.get(&lazy_key)
                    {
                        leaf_expr = init;
                        self.lazy_iterators.remove(&lazy_key);
                    }
                    let Some(place_expr) = self.mutable_zip_leaf_place(leaf_expr) else {
                        return Err("zip mutable place".into());
                    };
                    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = leaf_pat.kind
                    else {
                        return Err("mutable zip binding".into());
                    };
                    if !matches!(
                        self.check.instantiate(self.check.node_type(leaf_pat.hir_id)).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    ) {
                        return Err("mutable zip binding".into());
                    }
                    let mut place_setup = Vec::new();
                    let Some((access, len)) =
                        self.mutable_iteration_place(place_expr, &mut place_setup, &binder)?
                    else {
                        return Err("mutable zip place".into());
                    };
                    setup.extend(place_setup);
                    self.bindings.insert(key, access);
                    length = Some(match length {
                        Some(previous) => {
                            self.zip_length(leaf_source, &previous, &len, None, &mut setup)?
                        }
                        None => len,
                    });
                } else {
                    let mut leaf_steps = Vec::new();
                    let mut leaf_item = item.clone();
                    let (leaf_base, indexable) = self.pipeline_mode(
                        leaf_source,
                        true,
                        &mut setup,
                        &mut leaf_steps,
                        &mut leaf_item,
                        true,
                    )?;
                    let positional = self.active_positional(&leaf_base, &mut leaf_steps);
                    let aligned = if !(indexable || positional.is_some())
                        || (!leaf_steps.is_empty() && positional.is_none())
                    {
                        self.aligned_zip_leaf_base(leaf_source)
                    } else {
                        None
                    };
                    if let Some(base_expr) = aligned {
                        self.index_zip_leaf(base_expr, &item, &binder, &mut leaf_steps, &mut leaf_item)?;
                    }
                    if aligned.is_none()
                        && (!(indexable || positional.is_some())
                            || (!leaf_steps.is_empty() && positional.is_none()))
                    {
                        return Err("zip iterable".into());
                    }
                    steps.extend(leaf_steps);
                    let leaf_value = if positional.is_some() || aligned.is_some() {
                        leaf_item.clone()
                    } else {
                        format!("{leaf_base}[{binder}]")
                    };
                    self.bind_pattern(leaf_pat, &leaf_value, &mut steps)?;
                    let leaf_len = if let Some(base_expr) = aligned {
                        format!("{}.len()", self.expr(base_expr)?)
                    } else {
                        positional
                            .map(|positional| positional.len.to_string())
                            .unwrap_or_else(|| format!("{leaf_base}.len()"))
                    };
                    length = Some(match length {
                        Some(previous) => {
                            self.zip_length(leaf_source, &previous, &leaf_len, None, &mut setup)?
                        }
                        None => leaf_len,
                    });
                }
            }
            let Some(length) = length else {
                return Err("empty zip".into());
            };
            if let Some(limit) = zip_take {
                let limit_value = self.expr(limit)?;
                setup.push(format!("if {limit_value} < {length} {{ {length} = {limit_value} }}"));
            }
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            setup.push(format!("for {binder} in 0..{length} {}", block(&steps)));
            return Ok(block(&setup));
        }
        let mut leaves = Vec::new();
        let scanned = self.symbolic_chunk_leaves(zip_source, field.pat, &mut leaves);
        if scanned
            && leaves.len() > 1
            && leaves.iter().filter(|leaf| leaf.2.is_some()).count() == 1
        {
            if let Some(key) = zip_head_lazy {
                self.lazy_iterators.remove(&key);
            }
            let mut length: Option<String> = None;
            let mut window = None;
            for (leaf, leaf_pat, mutable) in leaves {
                let len = if let Some((leaf_receiver_base, width, lazy_key)) = mutable {
                    if let Some(lazy_key) = lazy_key {
                        self.lazy_iterators.remove(&lazy_key);
                    }
                    let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = leaf_pat.kind else {
                        return Err("mutable array chunk zip pattern".into());
                    };
                    let n = leaf.hir_id.local_id.as_u32();
                    let size = self.unique_local(format!("baZipChunkWidth{n}"));
                    let len = self.unique_local(format!("baZipChunksLen{n}"));
                    let (place, total, offset) = match width {
                        ChunkWidth::Const(width) => {
                            let owned = self
                                .mutable_array_chunk_owner(leaf_receiver_base)?
                                .ok_or("mutable array chunks place")?;
                            setup.push(format!("let {size}: u64 = {}", self.const_param(width)?));
                            owned
                        }
                        ChunkWidth::Runtime(width) => {
                            let receiver = leaf_receiver_base;
                            let mut place_setup = Vec::new();
                            let place = if self.contains_partial_slice(receiver) {
                                self.mutable_subslice_view(receiver, &mut place_setup)?
                                    .ok_or("mutable slice chunk owner")?
                            } else {
                                self.exclusive_place(receiver, &mut place_setup)?
                                    .ok_or("mutable slice chunk owner")?
                            };
                            setup.extend(place_setup);
                            setup.push(format!("let {size}: u64 = {}", self.expr(width)?));
                            // chunks_exact_mut rejects a zero width when the
                            // adapter is constructed, even on empty storage.
                            setup.push(format!("assert {size} > 0"));
                            (place.clone(), format!("{place}.len()"), None)
                        }
                    };
                    setup.push(format!("let {len}: u64 = ({total}) / {size}"));
                    window = Some((
                        key,
                        crate::lower::MutableSliceChunk {
                            source: place,
                            width: size,
                            at: binder.clone(),
                            window: offset.map(|start| {
                                let end = format!("({start}) + ({total})");
                                (start, end)
                            }),
                        },
                    ));
                    len
                } else {
                    let mut leaf_steps = Vec::new();
                    let mut leaf_item = item.clone();
                    let (leaf_source, indexable) = self.pipeline_mode(
                        leaf, true, &mut setup, &mut leaf_steps, &mut leaf_item, true,
                    )?;
                    let positional = self.active_positional(&leaf_source, &mut leaf_steps);
                    let (value, len) =
                        match positional {
                            Some(positional) => (leaf_item, positional.len),
                            None if indexable && leaf_steps.is_empty() => {
                                (format!("{leaf_source}[{binder}]"), format!("{leaf_source}.len()"))
                            }
                            None => {
                                let aligned = self.aligned_zip_leaf_base(leaf);
                                if let Some(base_expr) = aligned {
                                    let base = self.expr(base_expr)?;
                                    self.index_zip_leaf(base_expr, &item, &binder, &mut leaf_steps, &mut leaf_item)?;
                                    // Adapter steps run inside the loop at the
                                    // zip ordinal; the chain neither skips nor
                                    // reorders, so the item lines up one-to-one.
                                    (leaf_item.clone(), format!("{base}.len()"))
                                } else {
                                    return Err("zip iterable".into());
                                }
                            }
                        };
                    steps.extend(leaf_steps);
                    self.bind_pattern(leaf_pat, &value, &mut steps)?;
                    len
                };
                length = Some(match length {
                    Some(left) => self.zip_length(leaf, &left, &len, None, &mut setup)?,
                    None => len,
                });
            }
            let mut length = length.ok_or("empty zip")?;
            if let Some(limit) = zip_take {
                let shorter = self.unique_local(format!("baZipTake{}", source.hir_id.local_id.as_u32()));
                let limit = self.expr(limit)?;
                setup.push(format!("let {shorter}: u64 = {limit}"));
                let taken = self.unique_local(format!("baZipTaken{}", source.hir_id.local_id.as_u32()));
                setup.push(format!(
                    "let {taken}: u64 = if {shorter} < {length} {{ {shorter} }} else {{ {length} }}"
                ));
                length = taken;
            }
            let (key, chunk) = window.ok_or("mutable array chunks place")?;
            self.mutable_slice_chunks.insert(key, chunk);
            let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
            self.mutable_slice_chunks.remove(&key);
            steps.push(lowered?);
            setup.push(format!("for {binder} in 0..{length} {}", block(&steps)));
            return Ok(block(&setup));
        }
        let mut fixed_mutable = None;
        let mut fixed_shared = Vec::new();
        if self.fixed_chunk_zip_parts(zip_source, field.pat, &mut fixed_mutable, &mut fixed_shared)
            && let Some((base, width, mutable_pat, lazy_key)) = fixed_mutable
            && fixed_shared.len() > 1
        {
            if let Some(lazy_key) = lazy_key {
                self.lazy_iterators.remove(&lazy_key);
            }
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = mutable_pat.kind else {
                return Err("mutable array chunk zip pattern".into());
            };
            if !matches!(
                self.check.instantiate(self.check.node_type(key)).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            ) {
                return Err("mutable array chunk zip pattern".into());
            }
            let Some((source_place, chunk_count, chunk_offset)) =
                self.mutable_array_chunk_owner(base)?
            else {
                return Err("mutable array chunks place".into());
            };
            let chunk_len = self.unique_local(format!(
                "baZipChunksLen{}",
                source.hir_id.local_id.as_u32()
            ));
            setup.push(format!("let {chunk_len}: u64 = {chunk_count} / {width}"));
            let mut length = chunk_len;
            for (leaf, leaf_pat) in fixed_shared {
                let mut leaf_steps = Vec::new();
                let mut leaf_item = item.clone();
                let (leaf_source, _) = self.pipeline_mode(
                    leaf,
                    true,
                    &mut setup,
                    &mut leaf_steps,
                    &mut leaf_item,
                    true,
                )?;
                let Some(positional) = self.active_positional(&leaf_source, &mut leaf_steps)
                else {
                    return Err("zip iterable".into());
                };
                steps.extend(leaf_steps);
                self.bind_pattern(leaf_pat, &leaf_item, &mut steps)?;
                length = self.zip_length(leaf, &length, &positional.len, None, &mut setup)?;
            }
            if let Some(limit) = zip_take {
                let limit_value = self.expr(limit)?;
                setup.push(format!("if {limit_value} < {length} {{ {length} = {limit_value} }}"));
            }
            self.mutable_array_chunks.insert(
                key,
                crate::lower::MutableArrayChunk {
                    source: source_place,
                    width,
                    at: binder.clone(),
                    offset: chunk_offset,
                },
            );
            let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
            self.mutable_array_chunks.remove(&key);
            steps.push(lowered?);
            setup.push(format!("for {binder} in 0..{length} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let E::MethodCall(zip, left, [right], _) = zip_source.kind
            && zip.ident.name.as_str() == "zip"
            && self.iterator_method(zip_source, "zip")
            && let PatKind::Tuple([first, second], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
        {
            let lazy = |expr: &'tcx Expr<'tcx>| {
                if let E::Path(ref path) = expr.kind
                    && let Res::Local(key) = self.check.qpath_res(path, expr.hir_id)
                {
                    return self
                        .lazy_iterators
                        .get(&key)
                        .copied()
                        .map(|init| (key, init));
                }
                None
            };
            let left_lazy = lazy(left);
            let right_lazy = lazy(right);
            let left_expr = left_lazy.map_or(left, |(_, init)| init);
            let right_expr = right_lazy.map_or(right, |(_, init)| init);
            let left_chunks = self.direct_mutable_array_chunks_parts(left_expr);
            let right_chunks = self.direct_mutable_array_chunks_parts(right_expr);
            if left_chunks.is_some() != right_chunks.is_some() {
                let mutable_left = left_chunks.is_some();
                if let Some((lazy_key, _)) = if mutable_left { left_lazy } else { right_lazy } {
                    self.lazy_iterators.remove(&lazy_key);
                }
                let (base, width, _) = left_chunks.or(right_chunks).unwrap();
                let mutable_pat = if mutable_left { first } else { second };
                let other_pat = if mutable_left { second } else { first };
                let other = if mutable_left { right } else { left };
                let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = mutable_pat.kind
                else {
                    return Err("mutable array chunk zip pattern".into());
                };
                if !matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return Err("mutable array chunk zip pattern".into());
                }
                let Some((source_place, source_len, source_offset)) =
                    self.mutable_array_chunk_owner(base)?
                else {
                    return Err("mutable array chunks place".into());
                };
                let mut other_steps = Vec::new();
                let (other_source, indexable) =
                    self.pipeline(other, true, &mut setup, &mut other_steps, &mut item)?;
                let positional_other = self.active_positional(&other_source, &mut other_steps);
                if !(indexable || positional_other.is_some())
                    || (!other_steps.is_empty() && positional_other.is_none())
                {
                    return Err("zip iterable".into());
                }
                steps.extend(other_steps);
                let other_value = if positional_other.is_some() {
                    item.clone()
                } else {
                    format!("{other_source}[{binder}]")
                };
                self.mutable_array_chunks.insert(
                    key,
                    crate::lower::MutableArrayChunk {
                        source: source_place.clone(),
                        width,
                        at: binder.clone(),
                        offset: source_offset,
                    },
                );
                self.bind_pattern(other_pat, &other_value, &mut steps)?;
                let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                self.mutable_array_chunks.remove(&key);
                steps.push(lowered?);
                let chunk_len =
                    self.unique_local(format!("baZipChunksLen{}", source.hir_id.local_id.as_u32()));
                setup.push(format!(
                    "let {chunk_len}: u64 = {source_len} / {width}"
                ));
                let other_len = positional_other
                    .map(|positional| positional.len)
                    .unwrap_or_else(|| format!("{other_source}.len()"));
                let len = self.zip_length(
                    source, &chunk_len, &other_len, zip_take, &mut setup,
                )?;
                setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
                return Ok(block(&setup));
            }
        }
        if let E::MethodCall(zip, left, [right], _) = zip_source.kind
            && zip.ident.name.as_str() == "zip"
            && self.iterator_method(zip_source, "zip")
            && let PatKind::Tuple([first, second], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
        {
            let lazy = |expr: &'tcx Expr<'tcx>| {
                if let E::Path(ref path) = expr.kind
                    && let Res::Local(key) = self.check.qpath_res(path, expr.hir_id)
                {
                    return self
                        .lazy_iterators
                        .get(&key)
                        .copied()
                        .map(|init| (key, init));
                }
                None
            };
            let left_lazy = lazy(left);
            let right_lazy = lazy(right);
            let left_expr = left_lazy.map_or(left, |(_, init)| init);
            let right_expr = right_lazy.map_or(right, |(_, init)| init);
            let left_chunks = self.direct_mutable_exact_chunks_parts(left_expr);
            let right_chunks = self.direct_mutable_exact_chunks_parts(right_expr);
            if left_chunks.is_some() != right_chunks.is_some() {
                let mutable_left = left_chunks.is_some();
                if let Some((lazy_key, _)) = if mutable_left { left_lazy } else { right_lazy } {
                    self.lazy_iterators.remove(&lazy_key);
                }
                let (base, width, _element) = left_chunks.or(right_chunks).unwrap();
                let mutable_pat = if mutable_left { first } else { second };
                let other_pat = if mutable_left { second } else { first };
                let other = if mutable_left { right } else { left };
                let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = mutable_pat.kind
                else {
                    return Err("mutable exact chunk zip pattern".into());
                };
                if !matches!(
                    self.check.instantiate(self.check.node_type(key)).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) {
                    return Err("mutable exact chunk zip pattern".into());
                }
                let mut receiver_setup = Vec::new();
                let source_place = if self.contains_partial_slice(base) {
                    self.mutable_subslice_view(base, &mut receiver_setup)?
                } else {
                    self.exclusive_place(base, &mut receiver_setup)?
                }
                .ok_or("mutable exact chunks place")?;
                let width_name = self.unique_local(format!(
                    "baZipChunkWidth{}",
                    source.hir_id.local_id.as_u32()
                ));
                receiver_setup.push(format!("let {width_name}: u64 = {}", self.expr(width)?));
                receiver_setup.push(format!("assert {width_name} > 0"));
                let mut other_steps = Vec::new();
                // Method-call order evaluates the zip receiver before its
                // argument. Keep the chunk receiver and width on that side of
                // the other iterable's construction.
                let (other_source, indexable) = if mutable_left {
                    setup.extend(receiver_setup);
                    self.pipeline(other, true, &mut setup, &mut other_steps, &mut item)?
                } else {
                    let pipelined =
                        self.pipeline(other, true, &mut setup, &mut other_steps, &mut item)?;
                    setup.extend(receiver_setup);
                    pipelined
                };
                let positional_other = self.active_positional(&other_source, &mut other_steps);
                if !(indexable || positional_other.is_some())
                    || (!other_steps.is_empty() && positional_other.is_none())
                {
                    return Err("zip iterable".into());
                }
                steps.extend(other_steps);
                let other_value = if positional_other.is_some() {
                    item.clone()
                } else {
                    format!("{other_source}[{binder}]")
                };
                self.mutable_slice_chunks.insert(
                    key,
                    crate::lower::MutableSliceChunk {
                        source: source_place.clone(),
                        width: width_name.clone(),
                        at: binder.clone(),
                        window: None,
                    },
                );
                self.bind_pattern(other_pat, &other_value, &mut steps)?;
                let lowered = self.labeled(head.hir_id, false, |this| this.expr(some.body));
                self.mutable_slice_chunks.remove(&key);
                steps.push(lowered?);
                let chunk_len = self.unique_local(format!(
                    "baZipExactChunksLen{}",
                    source.hir_id.local_id.as_u32()
                ));
                setup.push(format!(
                    "let {chunk_len}: u64 = {source_place}.len() / {width_name}"
                ));
                let other_len = positional_other
                    .map(|positional| positional.len)
                    .unwrap_or_else(|| format!("{other_source}.len()"));
                let len = self.zip_length(
                    source, &chunk_len, &other_len, zip_take, &mut setup,
                )?;
                setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
                return Ok(block(&setup));
            }
        }
        if let E::MethodCall(zip, left, [right], _) = zip_source.kind
            && zip.ident.name.as_str() == "zip"
            && self.iterator_method(zip_source, "zip")
            && let PatKind::Tuple([first, second], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
        {
            // Either side may be a mutable slice iterator. Whether it is
            // written as iter_mut() or as the mutable slice itself, Rust has
            // already proven its elements disjoint; lower them as direct
            // places instead of materializing the iterator.
            let mutable_place = |expr: &'tcx Expr<'tcx>| {
                if let E::MethodCall(iter, place, [], _) = expr.kind
                    && iter.ident.name.as_str() == "iter_mut"
                    && self
                        .check
                        .type_dependent_def_id(expr.hir_id)
                        .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
                {
                    return Some(place);
                }
                if let ty::Ref(_, inner, hir::Mutability::Mut) = self.check.expr_ty(expr).kind()
                    && matches!(inner.kind(), ty::Array(..) | ty::Slice(..))
                {
                    return Some(expr);
                }
                None
            };
            let left_mutable = mutable_place(left);
            let right_mutable = mutable_place(right);
            if let (Some(left_place_expr), Some(right_place_expr)) = (left_mutable, right_mutable) {
                // Rust has already proven the two mutable iterators disjoint.
                // Both are therefore exact as indexed write-through places;
                // neither iterator has per-item effects to materialize.
                if let PatKind::Binding(hir::BindingMode::NONE, left_key, _, None) = first.kind
                    && let PatKind::Binding(hir::BindingMode::NONE, right_key, _, None) = second.kind
                    && matches!(
                        self.check.instantiate(self.check.node_type(first.hir_id)).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    )
                    && matches!(
                        self.check.instantiate(self.check.node_type(second.hir_id)).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    )
                {
                    let mut left_setup = Vec::new();
                    let mut right_setup = Vec::new();
                    if let Some((left_access, left_len)) =
                            self.mutable_iteration_place(left_place_expr, &mut left_setup, &binder)?
                        && let Some((right_access, right_len)) =
                            self.mutable_iteration_place(right_place_expr, &mut right_setup, &binder)?
                    {
                        setup.extend(left_setup);
                        setup.extend(right_setup);
                        self.bindings.insert(left_key, left_access);
                        self.bindings.insert(right_key, right_access);
                        steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
                        let len = self.zip_length(
                            source, &left_len, &right_len, zip_take, &mut setup,
                        )?;
                        setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
                        return Ok(block(&setup));
                    }
                }
            } else if left_mutable.is_some() != right_mutable.is_some() {
                let mutable_left = left_mutable.is_some();
                let place_expr = left_mutable.or(right_mutable).unwrap();
                let mutable_pat = if mutable_left { first } else { second };
                let other_pat = if mutable_left { second } else { first };
                let other = if mutable_left { right } else { left };
                if let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = mutable_pat.kind
                    && matches!(
                        self.check.instantiate(self.check.node_type(mutable_pat.hir_id)).kind(),
                        ty::Ref(_, _, hir::Mutability::Mut)
                    )
                {
                    let mut place_setup = Vec::new();
                    if let Some((access, len)) =
                        self.mutable_iteration_place(place_expr, &mut place_setup, &binder)?
                    {
                        // Rust evaluates the receiver before the zip argument.
                        // Index the mutable place once, on its own side of zip.
                        if mutable_left {
                            setup.append(&mut place_setup);
                        }
                        let mut pipe_setup = Vec::new();
                        let mut other_steps = Vec::new();
                        let mut pipe_item = item.clone();
                        let pipelined = self.pipeline_mode(other, true, &mut pipe_setup, &mut other_steps, &mut pipe_item, true);
                        if pipelined.is_ok() {
                            setup.extend(pipe_setup);
                            item = pipe_item;
                        }
                        if pipelined.is_err() && !mutable_left && zip_take.is_none() {
                            // A mapped chunk cursor can have an effectful or
                            // panicking conversion. Zip polls the immutable
                            // receiver before the mutable argument, so keep
                            // its conversion even for the final item that the
                            // shorter mutable side does not consume.
                            let mut chunk_setup = Vec::new();
                            let mut chunk_steps = Vec::new();
                            let mut chunk_item = binder.clone();
                            if !self.enumerated_chunk_candidate(other)
                                && let Ok(chunk_len) = self.chunk_loop(other, &mut chunk_setup, &mut chunk_steps, &mut chunk_item)
                            {
                                setup.extend(chunk_setup);
                                setup.extend(place_setup);
                                steps.extend(chunk_steps);
                                steps.push(format!("if {binder} >= {len} {{ break }}"));
                                self.bindings.insert(key, access);
                                self.bind_pattern(other_pat, &chunk_item, &mut steps)?;
                                steps.push(self.expr(some.body)?);
                                setup.push(format!("for {binder} in 0..{chunk_len} {}", block(&steps)));
                                return Ok(block(&setup));
                            }
                        }
                        let (other_source, indexable) = pipelined?;
                        setup.extend(place_setup);
                        let positional_other = self.active_positional(&other_source, &mut other_steps);
                        if !(indexable || positional_other.is_some())
                            || (!other_steps.is_empty() && positional_other.is_none())
                        {
                            return Err("zip iterable".into());
                        }
                        steps.extend(other_steps);
                        let other_value = if positional_other.is_some() {
                            item.clone()
                        } else {
                            format!("{other_source}[{binder}]")
                        };
                        self.bindings.insert(key, access);
                        self.bind_pattern(other_pat, &other_value, &mut steps)?;
                        steps.push(self.expr(some.body)?);
                        let other_len = positional_other
                            .map(|positional| positional.len)
                            .unwrap_or_else(|| format!("{other_source}.len()"));
                        let len = self.zip_length(
                            source, &len, &other_len, zip_take, &mut setup,
                        )?;
                        setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
                        return Ok(block(&setup));
                    }
                }
            }
        }
        if let E::MethodCall(zip, left, [right], _) = source.kind
            && zip.ident.name.as_str() == "zip"
            && let E::MethodCall(iter, place, [], _) = left.kind
            && iter.ident.name.as_str() == "iter_mut"
            && self.iterator_method(source, "zip")
            && self
                .check
                .type_dependent_def_id(left.hir_id)
                .is_some_and(|id| self.inherent_slice_method(id, &["iter_mut"]))
            && let ty = self.check.expr_ty(place).peel_refs()
            && (ty.is_array()
                || ty.is_slice()
                || ty
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did())))
            && let PatKind::Tuple([target, value], dots) = field.pat.kind
            && dots.as_opt_usize().is_none()
            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = target.kind
            && let Some((left_access, left_len)) =
                self.mutable_iteration_place(place, &mut setup, &binder)?
        {
            // Write through the left element. A tuple would hold a copy.
            let (right, indexable) =
                self.pipeline(right, true, &mut setup, &mut steps, &mut item)?;
            self.seal_positions(&right, &mut steps);
            if !indexable || !steps.is_empty() {
                return Err("zip iterable".into());
            }
            self.bindings.insert(key, left_access);
            self.bind_pattern(value, &format!("{right}[{binder}]"), &mut steps)?;
            steps.push(self.expr(some.body)?);
            let len = self.unique_local(format!("baZipLen{}", source.hir_id.local_id.as_u32()));
            setup.push(format!("let {len} = if {left_len} < {right}.len() {{ {left_len} }} else {{ {right}.len() }}"));
            setup.push(format!("for {binder} in 0..{len} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if let PatKind::Binding(_, iter_key, _, None) = outer.pat.kind {
            let source_ty = self.check.expr_ty(source);
            let iterator_ty = self.check.expr_ty(head);
            // IntoIterator for &mut I returns the borrow itself, and its
            // Iterator::next delegates to I. Keep the caller's place live
            // through each step, including early exits from the loop body.
            if source_ty == iterator_ty
                && let ty::Ref(_, inner, hir::Mutability::Mut) = *source_ty.kind()
                && self.expr_local(source).is_some()
                && let Some(tr) = self.tcx.lang_items().iterator_trait()
                && let E::Call(fun, [_]) = scrutinee.kind
                && let E::Path(ref path) = fun.kind
                && let Some(next) = self.check.qpath_res(path, fun.hir_id).opt_def_id()
                && self.tcx.is_lang_item(next, crate::LangItem::IteratorNext)
                && (matches!(inner.kind(), ty::Param(param)
                    if self.caller_param_has_trait(param.index, tr)
                        && self.program.functions[&self.key].traits.contains(&(tr, param.index)))
                    || (!inner.has_non_region_param()
                        && inner.ty_adt_def().is_some_and(|def| def.did().is_local())
                        && self.trait_bound_proven(tr, inner)))
                && self.stream_item(inner).is_none()
            {
                // Generic fn pointers use a read ABI and cannot carry an
                // owned accumulator back through the loop.
                if normalized_signature(self.tcx, self.key)?.inputs().iter().any(|ty| {
                    matches!(ty.kind(), ty::FnPtr(..)) && ty.has_non_region_param()
                }) {
                    return Err("borrowed iterator generic fn pointer".into());
                }
                let site = self.tcx.mk_args(&[inner.into()]);
                let advance = if matches!(inner.kind(), ty::Param(_)) {
                    self.call_operation_with_site(
                        scrutinee, tr, next, &[source], false, Some(site),
                    )?
                } else {
                    let (target, actual) = self.resolved(next, site);
                    if !target.is_local() {
                        return Err("borrowed iterator next".into());
                    }
                    let key = self.call_key(target, actual)?;
                    self.invoke_instantiated(key, &[source], None, Some(actual), None, None)?
                };
                self.bind_pattern(field.pat, &item, &mut steps)?;
                steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
                let body = block(&steps);
                return Ok(format!(
                    "while true {{ match move {advance} {{ .Some({binder}) => {body}, .None => break }} }}"
                ));
            }
            // A generic IntoIterator can produce a different state type.
            // Lower rustc's conversion and next calls through their existing
            // witnesses instead of treating the source as the iterator.
            let generic_into = matches!(source_ty.kind(), ty::Param(_))
                && matches!(iterator_ty.kind(), ty::Alias(..))
                && self.stream_item(source_ty).is_none();
            let local_iterator = source_ty == iterator_ty
                && matches!(source_ty.kind(), ty::Adt(def, _) if def.did().is_local());
            // A concrete local IntoIterator impl is exactly the conversion
            // rustc selected. Use the iterator protocol when the collection
            // itself is not one of the directly representable sources.
            let local_into_iterator = source_ty != iterator_ty
                && matches!(iterator_ty.kind(), ty::Adt(def, _) if def.did().is_local());
            // IntoIterator for I: Iterator takes ownership of the cursor.
            // A Copy input can still be read after the loop, so advance
            // a distinct local. An &mut I instead forwards to its owner.
            let next = if source_ty == iterator_ty
                && let ty::Param(param) = source_ty.kind()
                && self.expr_local(source).is_some()
                && self.stream_item(source_ty).is_none()
                && let Some(next) = self.tcx.lang_items().get(crate::LangItem::IteratorNext)
                && let Some(owner) = self.bound_trait(next, source_ty)
                && self.caller_param_has_trait(param.index, owner)
                && matches!(field.pat.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None))
                && self.closed_copy(self.check.pat_ty(field.pat))
            {
                let witness = self.iterator_next_witness(owner, next);
                let state = self.unique_local(format!("baIterator{}", head.hir_id.local_id.as_u32()));
                setup.push(format!("let {state} = {}", self.expr(source)?));
                Some(format!("{witness}.next(mut {state})"))
            } else if source_ty == iterator_ty
                && self.fixed_local(source)
                && let ty::Ref(_, inner, hir::Mutability::Mut) = source_ty.kind()
                && matches!(inner.kind(), ty::Param(_))
                && self.stream_item(*inner).is_none()
                && let Some(next) = self.tcx.lang_items().get(crate::LangItem::IteratorNext)
                && let Some(owner) = self.bound_trait(next, *inner)
            {
                let witness = self.iterator_next_witness(owner, next);
                Some(format!("{witness}.next(mut {})", self.expr(source)?))
            } else if generic_into || local_iterator || local_into_iterator {
                let suffix = head.hir_id.local_id.as_u32();
                let iterator = self.unique_local(format!("baIterator{suffix}"));
                let ty = self.ty(iterator_ty)?;
                let call_start = self.calls.len();
                let value = if local_iterator {
                    self.direct_value(source)?
                } else {
                    self.expr(head)?
                };
                // A regrouped slice owns the backing pixels. Rebuild the
                // original ChunksExact view for the duration of this loop
                // and dispatch next through the actual iterator impl.
                if local_iterator
                    && self.calls.len() == call_start + 1
                    && let Some(snapshot) = &self.program.functions[&self.calls[call_start].target].chunk_snapshot
                    && self.check.type_dependent_def_id(source.hir_id) == Some(self.calls[call_start].target.id)
                    && let ty::Adt(wrapper, args) = *iterator_ty.kind()
                    && let [field] = wrapper.non_enum_variant().fields.raw.as_slice()
                {
                    let chunk_ty = self.ty(field.ty(self.tcx, args).skip_normalization())?;
                    let owner = self.unique_local(format!("baOwner{suffix}"));
                    let end = self.unique_local(format!("baChunkEnd{suffix}"));
                    let data = format!("{owner}.data");
                    let width = format!("{owner}.width");
                    setup.push(format!("let {owner} = {value}"));
                    setup.push(format!("let {end} = {data}.len() - {data}.len() % {width}"));
                    let cursor = format!(
                        "{chunk_ty} {{ v: {data}[..{end}], rem: {data}[{end}..], chunk_size: {width}, front: 0u64, back: {end} }}"
                    );
                    setup.push(format!("let {iterator}: {ty} = {ty} {{ {}: {cursor} }}", snapshot.field));
                    self.chunk_loop_calls.insert(call_start);
                } else {
                    setup.push(format!("let {iterator}: {ty} = {value}"));
                }
                self.bindings.insert(iter_key, iterator);
                Some(self.expr(scrutinee)?)
            } else {
                None
            };
            if let Some(next) = next {
                let mut loop_steps = Vec::new();
                self.bind_pattern(field.pat, &item, &mut loop_steps)?;
                let body = self.labeled(head.hir_id, false, |this| this.expr(some.body))?;
                loop_steps.push(body);
                let iteration = format!(
                    "match {next} {{ .Some({binder}) => {}, .None => break }}",
                    block(&loop_steps)
                );
                setup.push(format!("while true {}", block(&[iteration])));
                return Ok(block(&setup));
            }
        }
        // A shared slice/vector loop copies each `Copy` element at the point
        // of use. Indexing the owner preserves shared access instead of
        // moving a value out of backing storage that another row view can
        // still observe.
        if for_label.is_none()
            && matches!(
                field.pat.kind,
                PatKind::Wild
                    | PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, _, _, None)
            )
            && let ty::Ref(_, shared, hir::Mutability::Not) = self.check.expr_ty(source).kind()
        {
            let shared = shared.peel_refs();
            let element = match shared.kind() {
                ty::Slice(element) | ty::Array(element, _) => Some(*element),
                ty::Adt(def, args)
                    if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(args) =>
                {
                    Some(args.type_at(0))
                }
                _ => None,
            };
            if let Some(element) = element {
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if !wide_int(element)
                    && self.tcx.type_is_copy_modulo_regions(env, element)
                    && self.plain_copy_data(element)
                {
                    let generic = matches!(element.kind(), ty::Param(_) | ty::Alias(..));
                    let witness = generic.then(|| self.copy_witness(element)).transpose()?;
                    if generic {
                        let freeze = self.tcx.lang_items().freeze_trait().ok_or("Freeze trait")?;
                        self.propagated_refs
                            .borrow_mut()
                            .push(ty::TraitRef::new(self.tcx, freeze, [element]));
                    }
                    let owner_expression = self.expr(source)?;
                    let mut owner_place = crate::program::strip_trivial_hir(source);
                    while let E::AddrOf(_, hir::Mutability::Not, inner) = owner_place.kind {
                        owner_place = crate::program::strip_trivial_hir(inner);
                    }
                    let owner = if crate::program::local_path_binding(&self.check, owner_place)
                        .is_some() && !self.reads_rebindable_ref(owner_place)
                    {
                        owner_expression
                    } else {
                        let owner = self.unique_local(format!(
                            "baSharedOwner{}",
                            head.hir_id.local_id.as_u32()
                        ));
                        setup.push(format!(
                            "let {owner}: {} = {owner_expression}",
                            self.ty(shared)?
                        ));
                        owner
                    };
                    let index = self.unique_local(format!(
                        "baSharedAt{}",
                        head.hir_id.local_id.as_u32()
                    ));
                    let access = format!("{owner}[{index}]");
                    let access = if let Some(witness) = &witness {
                        format!("{witness}.copy_value({access})")
                    } else {
                        access
                    };
                    steps.push(format!("let {binder}: {} = {access}", self.ty(element)?));
                    self.bind_pattern(field.pat, &binder, &mut steps)?;
                    steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
                    setup.push(format!(
                        "for {index} in 0u64..{owner}.len() {}",
                        block(&steps)
                    ));
                    return Ok(block(&setup));
                }
            }
        }
        let copy_pattern = matches!(field.pat.kind, PatKind::Ref(inner, ..)
            if matches!(inner.kind, PatKind::Binding(hir::BindingMode::NONE, _, _, None)));
        if let Some((next, _)) = self.copied_chain(source, copy_pattern, &mut setup)? {
            self.bind_pattern(field.pat, &binder, &mut steps)?;
            steps.push(self.labeled(head.hir_id, false, |this| this.expr(some.body))?);
            setup.push(Self::opaque_loop(&next, &binder, &steps));
            return Ok(block(&setup));
        }
        // Only direct shared iteration visits the whole set without running
        // an adapter that could select or mutate an order-dependent subset.
        let validation = matches!(self.check.expr_ty(source).kind(),
            ty::Ref(_, inner, hir::Mutability::Not) if self.program.types.hash_set(*inner))
            && self.order_free_validation_loop(field.pat, some.body);
        let order_free = validation || self.order_free_rebuild_loop(source, field.pat, some.body);
        self.hash_reduce = if order_free { 6 } else { 0 };
        let pipelined = if !order_free
            && let Some(order) = self.cloned_key_order(source, field.pat, some.body)?
        {
            Ok((order, false))
        } else {
            self.pipeline(source, false, &mut setup, &mut steps, &mut item)
        };
        let pipelined = pipelined.or_else(|error| {
            if self.check.expr_ty(source) == self.check.expr_ty(head)
                && setup.is_empty()
                && steps.is_empty()
                && let Ok(range) = self.mapped_chunks(source, &mut setup, &mut steps, &mut item)
            {
                return Ok((range, false));
            }
            Err(error)
        });
        self.hash_reduce = 0;
        let chunk_source = source;
        let (source, _) = match pipelined {
            Ok(pipelined) => pipelined,
            Err(error) => {
                if self.check.expr_ty(source) == self.check.expr_ty(head)
                    && let Ok(code) = self.machine_for_loop(
                        head, source, outer, scrutinee, field.pat, some.body,
                    )
                {
                    return Ok(code);
                }
                return Err(error);
            }
        };
        self.seal_positions(&source, &mut steps);
        self.bind_pattern(field.pat, &item, &mut steps)?;
        if let Some(origin) = self.chunk_origin(head, chunk_source, field.pat) {
            self.chunk_origins.insert(field.pat.hir_id, origin);
        }
        let body = self.labeled(head.hir_id, false, |this| this.expr(some.body));
        self.chunk_origins.remove(&field.pat.hir_id);
        let mut body = body?;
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

    // Vec::from_iter queries size_hint before pulling. The machine loop may
    // therefore only replace collect for iterator states whose size_hint is
    // arithmetic over the same inert cursor family; a hidden user iterator
    // could implement that shared method with interior-mutability effects.
    fn inert_machine_iterator(&self, ty: Ty<'tcx>, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        if self.program.types.integer_range(ty)
            || ty.ty_adt_def().is_some_and(|def| Some(def.did()) == crate::types::str_chars_def(self.tcx))
        {
            return true;
        }
        if let ty::Adt(def, args) = ty.kind() {
            if self.tcx.is_lang_item(def.did(), crate::LangItem::RangeFrom)
                && args.type_at(0).is_numeric()
            {
                return true;
            }
            if self
                .program
                .types
                .vec_into_iter_item(ty)
                .is_some_and(|item| self.program.types.is_copy(item))
            {
                return true;
            }
            return match crate::types::std_iter_adaptor(self.tcx, ty) {
                Some("chain") | Some("zip") => {
                    self.inert_machine_iterator(args.type_at(0), depth + 1)
                        && self.inert_machine_iterator(args.type_at(1), depth + 1)
                }
                Some("cycle") | Some("rev") | Some("take") => {
                    self.inert_machine_iterator(args.type_at(0), depth + 1)
                }
                _ => false,
            };
        }
        false
    }

    // Collect a concrete opaque/standard iterator by advancing one bound
    // cursor. Unlike a direct temporary `next` call, the iterator expression
    // is evaluated once outside the loop and every iteration observes the
    // same state machine. A trailing core `map` is the lazy adapter's exact
    // terminal behavior: pull one inner item, run the callback once, and stop
    // without running it after the inner iterator is empty.
    fn machine_collect(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let (source, mapper) = if let E::MethodCall(_, inner, [mapper], _) = recv.kind
            && self.iterator_method(recv, "map")
        {
            (inner, Some(mapper))
        } else {
            (recv, None)
        };
        let raw_receiver_ty = self.check.expr_ty(source);
        if raw_receiver_ty != self.check.expr_ty_adjusted(source)
            || !self.check.expr_adjustments(source).is_empty()
        {
            return Ok(None);
        }
        let iterator_ty = crate::types::reveal_local_iterators_deep(self.tcx, raw_receiver_ty, 0);
        if matches!(iterator_ty.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..)) {
            return Ok(None);
        }
        if iterator_ty == raw_receiver_ty
            && crate::types::std_iter_adaptor(self.tcx, iterator_ty).is_none()
        {
            return Ok(None);
        }
        if !self.inert_machine_iterator(iterator_ty, 0) {
            return Ok(None);
        }
        let output_ty = self.check.expr_ty(e);
        let ty::Adt(output_def, output_args) = output_ty.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, output_def.did())
            || !self.program.types.global_allocator(output_args)
        {
            return Ok(None);
        }
        let output_item_ty = output_args.type_at(0);
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Some(input_item_ty) = recv_item(self.tcx, env, iterator_ty) else {
            return Ok(None);
        };
        if mapper.is_none() && input_item_ty != output_item_ty {
            return Ok(None);
        }
        if let Some(mapper) = mapper {
            let ty::Closure(_, parts) = self.check.expr_ty(mapper).kind() else {
                return Ok(None);
            };
            if parts.as_closure().sig().skip_binder().output() != output_item_ty {
                return Ok(None);
            }
            let Some(map_method) = self.check.type_dependent_def_id(recv.hir_id) else {
                return Ok(None);
            };
            if traits::iterator_method_overridden(self.tcx, env, map_method, iterator_ty) {
                return Ok(None);
            }
        }
        let snapshot_item = |item_ty: Ty<'tcx>| {
            self.program.types.is_copy(item_ty) && self.program.types.inert_snapshot_element(item_ty)
        };
        if !snapshot_item(input_item_ty) || !snapshot_item(output_item_ty) {
            return Ok(None);
        }
        let Some(next_id) = self.tcx.lang_items().get(crate::LangItem::IteratorNext) else {
            return Ok(None);
        };
        let next_args = self.tcx.mk_args(&[iterator_ty.into()]);
        let (target, types) = self.resolved(next_id, next_args);
        if target == next_id || target.is_local() {
            return Ok(None);
        }
        let suffix = e.hir_id.local_id.as_u32();
        let iterator = self.unique_local(format!("baCollectIter{suffix}"));
        let next_name = self.unique_local(format!("baCollectNext{suffix}"));
        let item = self.unique_local(format!("baCollectItem{suffix}"));
        let acc = self.unique_local(format!("baCollectAcc{suffix}"));
        let iterator_type = self.ty(iterator_ty)?;
        let input_item_type = self.ty(input_item_ty)?;
        let output_type = self.ty(output_ty)?;
        let mut prelude = Vec::new();
        let push = if let Some(mapper) = mapper {
            let mapped = self.iterator_callback(mapper, &[&item], &mut prelude)?;
            format!("{{ {acc}.push({mapped}) }}")
        } else {
            format!("{{ {acc}.push({item}) }}")
        };
        let mut value = self.direct_value(source)?;
        if matches!(source.kind, E::Path(_) | E::Field(..))
            && !self.program.types.is_copy(raw_receiver_ty)
        {
            value = format!("move {value}");
        }
        prelude.insert(0, format!("let {acc}: {output_type} = []"));
        prelude.insert(0, format!("let {iterator}: {iterator_type} = {value}"));
        let Some(next) = self.external_mir_mut_call_bound(
            target,
            types,
            e,
            &iterator,
            iterator_ty,
        )? else {
            return Ok(None);
        };
        prelude.push(format!(
            "while true {}",
            block(&[
                format!("let {next_name}: Option<{input_item_type}> = {next}"),
                format!("match {next_name} {{ .Some({item}) => {push}, .None => break }}"),
            ])
        ));
        prelude.push(acc);
        Ok(Some(block(&prelude)))
    }

    // Validate one side of a machine zip: an opaque or standard iterator
    // whose `Iterator::next` resolves to external MIR, with a Copy inert
    // item. The inlined machine is the semantics, so no positional proof or
    // type recognition is needed beyond trait resolution.
    fn machine_pullable(
        &mut self,
        source: &'tcx Expr<'tcx>,
    ) -> Option<(Ty<'tcx>, Ty<'tcx>, DefId, ty::GenericArgsRef<'tcx>)> {
        let raw = self.check.expr_ty(source);
        if raw != self.check.expr_ty_adjusted(source) || !self.check.expr_adjustments(source).is_empty()
        {
            return None;
        }
        let iterator_ty = crate::types::reveal_local_iterators_deep(self.tcx, raw, 0);
        if matches!(iterator_ty.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..)) {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let item_ty = recv_item(self.tcx, env, iterator_ty)?;
        // The machine pulls each item once and moves it into the pair and
        // the output exactly once, so no duplication semantics are needed.
        // A provably Copy item copies exactly; other items must be inert
        // snapshots as in machine_collect.
        let copyable = self.tcx.type_is_copy_modulo_regions(env, item_ty);
        if !copyable
            && !(self.program.types.is_copy(item_ty)
                && self.program.types.inert_snapshot_element(item_ty))
        {
            return None;
        }
        let next_id = self.tcx.lang_items().get(crate::LangItem::IteratorNext)?;
        let next_args = self.tcx.mk_args(&[iterator_ty.into()]);
        let (target, types) = self.resolved(next_id, next_args);
        if target == next_id || target.is_local() {
            return None;
        }
        Some((iterator_ty, item_ty, target, types))
    }

    // Collect trailing map/filter adaptors over a `zip` whose two sides are
    // machine-inlinable opaque iterators. `Zip::next` polls the left side
    // first and the right side once per surviving left item, so a lockstep
    // loop with the two inlined state machines is the exact poll sequence.
    // A filter re-polls the pair source until the predicate passes, which
    // `continue` reproduces exactly: the pulls are the only effects and they
    // happen in the same order. Each closure is constructed once outside the
    // loop, exactly where Rust moves it into the adaptor.
    fn machine_zip_collect(
        &mut self,
        e: &'tcx Expr<'tcx>,
        recv: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let mut adaptors = Vec::new();
        let mut cur = recv;
        loop {
            let mut advanced = false;
            if let E::MethodCall(_, inner, [callback], _) = cur.kind {
                let map = self.iterator_method(cur, "map");
                let filter = !map && self.iterator_method(cur, "filter");
                if map || filter {
                    let inner_ty = crate::types::reveal_local_iterators_deep(
                        self.tcx,
                        self.check.expr_ty(inner),
                        0,
                    );
                    if let Some(method) = self.check.type_dependent_def_id(cur.hir_id)
                        && !traits::iterator_method_overridden(self.tcx, env, method, inner_ty)
                        && matches!(self.check.expr_ty(callback).kind(), ty::Closure(..))
                    {
                        adaptors.push((map, callback));
                        cur = inner;
                        advanced = true;
                    }
                }
            }
            if !advanced {
                break;
            }
        }
        let E::MethodCall(_, left, [right], _) = cur.kind else {
            return Ok(None);
        };
        if !self.iterator_method(cur, "zip") {
            return Ok(None);
        }
        let left_ty = crate::types::reveal_local_iterators_deep(self.tcx, self.check.expr_ty(left), 0);
        if let Some(zip_method) = self.check.type_dependent_def_id(cur.hir_id)
            && traits::iterator_method_overridden(self.tcx, env, zip_method, left_ty)
        {
            return Ok(None);
        }
        let Some((left_iter_ty, left_item_ty, left_target, left_types)) = self.machine_pullable(left)
        else {
            return Ok(None);
        };
        let Some((right_iter_ty, right_item_ty, right_target, right_types)) =
            self.machine_pullable(right)
        else {
            return Ok(None);
        };
        let output_ty = self.check.expr_ty(e);
        let ty::Adt(output_def, output_args) = output_ty.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, output_def.did())
            || !self.program.types.global_allocator(output_args)
        {
            return Ok(None);
        }
        let output_item_ty = output_args.type_at(0);
        // Pushing moves the item into the vector exactly once and every
        // adaptor step is linear, so no duplication semantics are needed on
        // the output element; it only has to be representable.
        self.ty(output_item_ty)?;
        let suffix = e.hir_id.local_id.as_u32();
        let left_iter = self.unique_local(format!("baZipLeftIter{suffix}"));
        let right_iter = self.unique_local(format!("baZipRightIter{suffix}"));
        let left_next = self.unique_local(format!("baZipLeftNext{suffix}"));
        let right_next = self.unique_local(format!("baZipRightNext{suffix}"));
        let left_item = self.unique_local(format!("baZipLeftItem{suffix}"));
        let right_item = self.unique_local(format!("baZipRightItem{suffix}"));
        let pair = self.unique_local(format!("baZipPairItem{suffix}"));
        let acc = self.unique_local(format!("baZipAcc{suffix}"));
        let left_iter_type = self.ty(left_iter_ty)?;
        let right_iter_type = self.ty(right_iter_ty)?;
        let left_item_type = self.ty(left_item_ty)?;
        let right_item_type = self.ty(right_item_ty)?;
        let output_type = self.ty(output_ty)?;
        let mut prelude = Vec::new();
        // Compose the adaptors inside-out: the filter closest to the zip
        // runs first, matching the pull order of the Rust adapter stack.
        let mut item_name = pair.clone();
        let mut composition = Vec::new();
        for (map, callback) in adaptors.iter().rev() {
            if *map {
                let mapped = self.unique_local(format!("baZipMapped{suffix}"));
                let value = self.iterator_callback(callback, &[&item_name], &mut prelude)?;
                composition.push(format!("let {mapped} = {value}"));
                item_name = mapped;
            } else {
                let decision = self.iterator_callback(callback, &[&item_name], &mut prelude)?;
                composition.push(format!("if !({decision}) {{ continue }}"));
            }
        }
        // Validate the collected element against what the outermost adaptor
        // produces. A trailing filter yields its input item, so only chains
        // whose outermost adaptor is a map (or that have no map at all) are
        // validated here; other shapes stay unsupported.
        match adaptors.first() {
            Some((true, callback)) => {
                let ty::Closure(_, parts) = self.check.expr_ty(callback).kind() else {
                    return Ok(None);
                };
                if parts.as_closure().sig().skip_binder().output() != output_item_ty {
                    return Ok(None);
                }
            }
            Some((false, _)) => {
                if adaptors.iter().any(|(map, _)| *map) {
                    return Ok(None);
                }
                let pair_ty = Ty::new_tup(self.tcx, &[left_item_ty, right_item_ty]);
                if pair_ty != output_item_ty {
                    return Ok(None);
                }
            }
            None => {
                let pair_ty = Ty::new_tup(self.tcx, &[left_item_ty, right_item_ty]);
                if pair_ty != output_item_ty {
                    return Ok(None);
                }
            }
        }
        let mut left_value = self.direct_value(left)?;
        if matches!(left.kind, E::Path(_) | E::Field(..)) && !self.program.types.is_copy(left_iter_ty)
        {
            left_value = format!("move {left_value}");
        }
        let mut right_value = self.direct_value(right)?;
        if matches!(right.kind, E::Path(_) | E::Field(..)) && !self.program.types.is_copy(right_iter_ty)
        {
            right_value = format!("move {right_value}");
        }
        let Some(left_next_code) = self.external_mir_mut_call_bound(
            left_target,
            left_types,
            e,
            &left_iter,
            left_iter_ty,
        )? else {
            return Ok(None);
        };
        let Some(right_next_code) = self.external_mir_mut_call_bound(
            right_target,
            right_types,
            e,
            &right_iter,
            right_iter_ty,
        )? else {
            return Ok(None);
        };
        let mut inner_lines = vec![format!("let {pair} = ({left_item}, {right_item})")];
        inner_lines.extend(composition);
        inner_lines.push(format!("{acc}.push({item_name})"));
        let inner = block(&inner_lines);
        prelude.insert(0, format!("let {acc}: {output_type} = []"));
        prelude.insert(0, format!("let {right_iter}: {right_iter_type} = {right_value}"));
        prelude.insert(0, format!("let {left_iter}: {left_iter_type} = {left_value}"));
        prelude.push(format!(
            "while true {}",
            block(&[
                format!("let {left_next}: Option<{left_item_type}> = {left_next_code}"),
                format!(
                    "match {left_next} {{ .Some({left_item}) => {}, .None => break }}",
                    block(&[
                        format!("let {right_next}: Option<{right_item_type}> = {right_next_code}"),
                        format!("match {right_next} {{ .Some({right_item}) => {inner}, .None => break }}"),
                    ])
                ),
            ])
        ));
        prelude.push(acc);
        Ok(Some(block(&prelude)))
    }

    // The one-byte read operation used by `io::Bytes::next`. Validate the
    // receiver trait method from rustc's own signature before adding the
    // witness row; a trait with a different shape is not `io::Read`'s byte
    // channel, regardless of its name.
    pub(super) fn io_byte_read_operation(&mut self, owner: DefId) -> Result<String, String> {
        let tcx = self.tcx;
        let Some(read) = tcx
            .associated_items(owner)
            .in_definition_order()
            .find(|item| item.name().as_str() == "read")
        else {
            return Err("io byte read operation".into());
        };
        let method = read.def_id;
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [receiver, buffer] = sig.inputs() else {
            return Err("io byte read signature".into());
        };
        let valid_receiver = matches!(
            receiver.kind(),
            ty::Ref(_, inner, hir::Mutability::Mut)
                if matches!(inner.kind(), ty::Param(param) if param.index == 0)
        );
        let valid_buffer = matches!(
            buffer.kind(),
            ty::Ref(_, inner, hir::Mutability::Mut)
                if matches!(inner.kind(), ty::Slice(element) if *element == tcx.types.u8)
        );
        let Some((ok, error)) = result_parts(tcx, sig.output()) else {
            return Err("io byte read result".into());
        };
        let valid_error = error.ty_adt_def().is_some_and(|def| {
            crate::types::is_io_error(tcx, def.did())
        });
        if sig.safety().is_unsafe()
            || sig.c_variadic()
            || !valid_receiver
            || !valid_buffer
            || ok != tcx.types.usize
            || !valid_error
        {
            return Err("io byte read signature".into());
        }
        let result = self.ty(sig.output())?;
        if !self.operations.iter().any(|operation| {
            operation.owner == owner && operation.method == method
        }) {
            self.operations.push(Operation {
                owner,
                method,
                name: "read".into(),
                declaration: format!("fn read(mut arg0: Self, mut arg1: [u8]) -> {result}"),
                result,
                arg_count: 2,
                fallible: false,
                error_value: false,
                constant: false,
                projection: None,
                method_types: Vec::new(),
                nested_witness: None,
                witness: None,
                byte_buffer_args: Vec::new(),
            });
        }
        Ok(format!("{}.read", crate::types::trait_name(tcx, owner)))
    }

    // Check the *selected* Self as well as the receiver type. A method
    // taking an owned reader could use an override of Read::bytes. For
    // &mut R the standard forwarding impl owns only the reborrow.
    fn generic_io_bytes(
        &self,
        call: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, DefId)> {
        let E::MethodCall(_, reader, [], _) = call.kind else { return None };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let owner = self.tcx.trait_of_assoc(method)?;
        if method.is_local() || self.tcx.def_path_str(method) != "std::io::Read::bytes"
            || !self.fixed_local(reader)
        {
            return None;
        }
        let receiver = self.check.expr_ty(reader);
        let ty::Ref(_, inner, hir::Mutability::Mut) = *receiver.kind() else { return None };
        (matches!(inner.kind(), ty::Param(_))
            && matches!(self.check.node_args(call.hir_id).type_at(0).kind(),
                ty::Ref(_, target, hir::Mutability::Mut) if *target == inner))
            .then_some((reader, owner))
    }

    fn io_bytes_place(&mut self, reader: &'tcx Expr<'tcx>, owner: DefId) -> Code {
        let root = self.origin(reader).ok_or("byte reader origin")?;
        self.effects.mutable.insert(root);
        let inner = self.check.expr_ty(reader).peel_refs();
        self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [inner]));
        self.expr(reader)
    }

    pub(super) fn lazy_io_scan(&self, init: &'tcx Expr<'tcx>) -> bool {
        matches!(init.kind, E::MethodCall(_, bytes, [seed, step], _)
            if self.iterator_method(init, "scan")
                && self.generic_io_bytes(bytes).is_some()
                && matches!(seed.kind, E::Lit(_))
                && self.check.expr_ty(seed).is_primitive()
                && matches!(step.kind, E::Closure(closure)
                    if self.tcx.closure_captures(closure.def_id).is_empty()))
    }

    // Only advance the source when the loop asks for an item. Scan can
    // terminate before EOF, and a rejected filter item needs a fresh read.
    fn io_bytes_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        item_pat: &'tcx Pat<'tcx>,
        body: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if self.check.expr_ty(head) != self.check.expr_ty(source) {
            return Ok(None);
        }
        let (inner, filter) = match source.kind {
            E::MethodCall(_, inner, [filter], _) if self.iterator_method(source, "filter") => {
                (inner, Some(filter))
            }
            _ => (source, None),
        };
        let scan = self.iterator_initializer(inner);
        let (bytes, step) = match scan.kind {
            E::MethodCall(_, bytes, [seed, step], _) if self.iterator_method(scan, "scan") => {
                (bytes, Some((seed, step)))
            }
            _ => (scan, None),
        };
        let Some((reader, owner)) = self.generic_io_bytes(bytes) else { return Ok(None) };
        if let Some(key) = self.expr_local(inner) {
            self.lazy_iterators.remove(&key);
        }
        let object = self.io_bytes_place(reader, owner)?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let result = recv_item(self.tcx, env, self.check.expr_ty(bytes)).ok_or("byte item")?;
        let suffix = head.hir_id.local_id.as_u32();
        let poll = self.io_byte_poll(&object, owner, result, suffix)?;
        let raw = self.unique_local(format!("baRawByte{suffix}"));
        let mut setup = Vec::new();
        let mut lines = vec![format!(
            "let {raw} = match move {poll} {{ .None => break, .Some(x) => x }}"
        )];
        let item = if let Some((seed, step)) = step {
            let state_ty = self.check.expr_ty(seed);
            let output = self.check.pat_ty(item_pat);
            if !state_ty.is_primitive() || wide_int(state_ty)
                || self.program.types.borrowed(output)
                || output.has_non_region_param()
            {
                return Err("byte scan types".into());
            }
            let state = self.unique_local(format!("baByteState{suffix}"));
            let apply = self.scan_callback_literal(step)?;
            let mapped = self.unique_local(format!("baByteMapped{suffix}"));
            setup.push(format!("let {state}: {} = {}", self.ty(state_ty)?, self.expr(seed)?));
            self.program.types.witness_declarations.borrow_mut().insert(
                "baScanStep".into(),
                "priv fn baScanStep<S, I, T>(mut state: S, move item: I, f: (mut S, move I) -> Option<T>) -> Option<T> { f(mut state, move item) }".into(),
            );
            lines.push(format!(
                "let {mapped} = match move baScanStep(mut {state}, move {raw}, {apply}) {{ .None => break, .Some(x) => x }}"
            ));
            mapped
        } else {
            raw
        };
        if let Some(filter) = filter {
            let E::Closure(closure) = filter.kind else { return Err("byte filter".into()) };
            if !self.tcx.closure_captures(closure.def_id).is_empty() {
                return Err("byte filter captures".into());
            }
            // Filter lends the whole item to its predicate. Keep an
            // affine tuple intact until the accepted item is moved.
            let keep = self.closure_literal(filter, None)?;
            self.program.types.witness_declarations.borrow_mut().insert(
                "baByteFilter".into(),
                "priv fn baByteFilter<T>(item: T, keep: (T) -> bool) -> bool { keep(item) }".into(),
            );
            lines.push(format!("if !baByteFilter({item}, {keep}) {{ continue }}"));
        }
        let pat = self.tuple_binding(item_pat, false)?;
        lines.push(format!("let {pat} = move {item}"));
        lines.push(self.loop_body(head.hir_id, false, body)?);
        setup.push(format!("while true {}", block(&lines)));
        Ok(Some(block(&setup)))
    }

    // `io::Bytes` is a transparent lazy wrapper around the mutable reader.
    // When the binding is used only as the receiver of standard
    // `Iterator::next` calls, the wrapper itself has no representation or
    // drop effect; erase it and inline the exact one-byte next operation at
    // each typed call site. Any escape or other use leaves the wrapper
    // unsupported instead of guessing a state representation.
    pub(super) fn io_bytes_binding(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, reader, [], _) = init.kind else {
            return Ok(false);
        };
        if !matches!(reader.kind, E::Path(_)) {
            return Ok(false);
        }
        let ty::Ref(_, object, hir::Mutability::Mut) = *self.check.expr_ty(reader).kind() else {
            return Ok(false);
        };
        let Some(owner) = crate::types::dynamic(object) else {
            return Ok(false);
        };
        let Some(bytes_method) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        if self.tcx.trait_of_assoc(bytes_method) != Some(owner)
            || self.tcx.item_name(bytes_method).as_str() != "bytes"
        {
            return Ok(false);
        }

        struct Scan<'a, 'tcx> {
            tcx: ty::TyCtxt<'tcx>,
            check: &'tcx TypeckResults<'tcx>,
            key: hir::HirId,
            sites: Vec<hir::HirId>,
            invalid: bool,
            marker: std::marker::PhantomData<&'a ()>,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if let E::Path(ref path) = expr.kind
                    && self.check.qpath_res(path, expr.hir_id) == Res::Local(self.key)
                {
                    let mut valid = false;
                    if let hir::Node::Expr(parent) = self.tcx.parent_hir_node(expr.hir_id)
                        && let E::MethodCall(_, receiver, [], _) = parent.kind
                        && receiver.hir_id == expr.hir_id
                        && let Some(method) = self.check.type_dependent_def_id(parent.hir_id)
                        && self
                            .tcx
                            .trait_of_assoc(method)
                            .is_some_and(|owner| self.tcx.is_lang_item(owner, crate::LangItem::Iterator))
                        && self.tcx.item_name(method).as_str() == "next"
                    {
                        valid = true;
                        self.sites.push(parent.hir_id);
                    }
                    if !valid {
                        self.invalid = true;
                    }
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan {
            tcx: self.tcx,
            check: self.check.raw,
            key,
            sites: Vec::new(),
            invalid: false,
            marker: std::marker::PhantomData,
        };
        intravisit::Visitor::visit_block(&mut scan, block);
        if scan.invalid || scan.sites.is_empty() {
            return Ok(false);
        }
        let object = self.expr(reader)?;
        for site in scan.sites {
            let node = self.tcx.hir_node(site);
            let hir::Node::Expr(next) = node else {
                return Err("io bytes next site".into());
            };
            let code = self.io_bytes_next_code(&object, owner, next)?;
            self.expr_substitutions.insert(site, code);
        }
        Ok(true)
    }

    fn io_bytes_next_code(
        &mut self,
        object: &str,
        owner: DefId,
        next: &'tcx Expr<'tcx>,
    ) -> Code {
        let next_ty = self.check.expr_ty(next);
        let Some(item_ty) = self.program.types.option_payload(next_ty) else {
            return Err("io bytes next item type".into());
        };
        self.io_byte_poll(object, owner, item_ty, next.hir_id.local_id.as_u32())
    }

    fn io_byte_poll(&mut self, object: &str, owner: DefId, item_ty: Ty<'tcx>, suffix: u32) -> Code {
        let Some((ok, error)) = result_parts(self.tcx, item_ty) else {
            return Err("io bytes item result".into());
        };
        if ok != self.tcx.types.u8
            || error
                .ty_adt_def()
                .is_none_or(|def| !crate::types::is_io_error(self.tcx, def.did()))
        {
            return Err("io bytes item result".into());
        }
        let result_type = self.ty(item_ty)?;
        let read_operation = self.io_byte_read_operation(owner)?;
        let storage = self.unique_local(format!("baBytesByte{suffix}"));
        let item = self.unique_local(format!("baBytesItem{suffix}"));
        let byte_eof = self.unique_local(format!("baBytesEof{suffix}"));
        let read_result = self.unique_local(format!("baBytesRead{suffix}"));
        let ok_value = self.unique_local(format!("baBytesOk{suffix}"));
        let err_value = self.unique_local(format!("baBytesErr{suffix}"));
        let option_type = format!("Option<{result_type}>");
        let retry = block(&[
            format!("let {read_result} = {read_operation}(mut {object}, mut {storage}[..])"),
            format!(
                "match {read_result} {{ .Ok(n) => {{ if n == 0u64 {{ {byte_eof} = true }} else {{ let {ok_value}: {result_type} = .Ok({storage}[0u64])\n{item} = .Some({ok_value}) }} }}, .Err(e) => {{ if e.kind == .Interrupted {{ }} else {{ let {err_value}: {result_type} = .Err(e)\n{item} = .Some({err_value}) }} }} }}"
            ),
        ]);
        Ok(block(&[
            format!("let {storage} = [0u8]"),
            format!("let {item}: {option_type} = .None"),
            format!("let {byte_eof}: bool = false"),
            format!("while !{byte_eof} && {item} is .None {retry}"),
            item,
        ]))
    }

    fn separated_ascii_predicate(&self, expr: &Expr<'tcx>) -> bool {
        let E::Closure(closure) = expr.kind else {
            return false;
        };
        self.tcx
            .closure_captures(closure.def_id)
            .iter()
            .all(|capture| capture.is_by_ref())
    }

    // Compile exactly the for-loop desugaring of
    // `reader.bytes().skip_while(p).take_while(q)`. The outer consumer is
    // rustc's `Iterator::next` call, not `fold` or `try_fold`: this is
    // verified from the desugared scrutinee and from identity of the
    // into-iterator type. State therefore consists exactly of Bytes plus
    // the two adapter flags. The byte storage intentionally survives an
    // Interrupted retry, matching `inlined_slow_read_byte`.
    fn separated_ascii_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        scrutinee: &'tcx Expr<'tcx>,
        item_pat: &'tcx hir::Pat<'tcx>,
        body_expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, skip_source, [take_predicate], _) = source.kind else {
            return Ok(None);
        };
        if !self.iterator_method(source, "take_while") {
            return Ok(None);
        }
        let E::MethodCall(_, bytes_call, [skip_predicate], _) = skip_source.kind else {
            return Ok(None);
        };
        if !self.iterator_method(skip_source, "skip_while") {
            return Ok(None);
        }
        let E::MethodCall(_, reader, [], _) = bytes_call.kind else {
            return Ok(None);
        };
        let ty::Ref(_, object, hir::Mutability::Mut) = *self.check.expr_ty(reader).kind() else {
            return Ok(None);
        };
        let Some(owner) = crate::types::dynamic(object) else {
            return Ok(None);
        };
        let Some(bytes_method) = self.check.type_dependent_def_id(bytes_call.hir_id) else {
            return Ok(None);
        };
        if self.tcx.trait_of_assoc(bytes_method) != Some(owner)
            || self.tcx.item_name(bytes_method).as_str() != "bytes"
            || self.check.expr_ty(source) != self.check.expr_ty(head)
            || !matches!(reader.kind, E::Path(_))
            || !self.separated_ascii_predicate(skip_predicate)
            || !self.separated_ascii_predicate(take_predicate)
        {
            return Ok(None);
        }
        // The desugared scrutinee must be the standard next call. It is the
        // only operation a for loop performs on the outer adapter; fold and
        // try_fold cannot be selected here.
        let next_is_iterator = matches!(
            scrutinee.kind,
            E::Call(fun, [_])
                if matches!(fun.kind, E::Path(ref path)
                    if matches!(self.check.qpath_res(path, fun.hir_id), Res::Def(_, id)
                        if self.tcx.is_lang_item(id, crate::LangItem::IteratorNext)))
        );
        if !next_is_iterator
            || self.program.functions[&self.key]
                .mutable_virtual_calls
                .get(&head.hir_id)
                .copied()
                != Some(owner)
        {
            return Ok(None);
        }
        let Some(root) = self.origin(reader) else {
            return Err("separated ascii reader root".into());
        };
        let object = self.program.functions[&self.key].params[root].0.clone();
        let next_ty = self.check.expr_ty(scrutinee);
        let Some(item_ty) = self.program.types.option_payload(next_ty) else {
            return Err("separated ascii item type".into());
        };
        let Some((ok, error)) = result_parts(self.tcx, item_ty) else {
            return Err("separated ascii item result".into());
        };
        if ok != self.tcx.types.u8
            || error
                .ty_adt_def()
                .is_none_or(|def| !crate::types::is_io_error(self.tcx, def.did()))
        {
            return Err("separated ascii item result".into());
        }
        let result_type = self.ty(item_ty)?;
        let read_operation = self.io_byte_read_operation(owner)?;
        let suffix = head.hir_id.local_id.as_u32();
        let skip_flag = self.unique_local(format!("baSkipWhileFlag{suffix}"));
        let take_flag = self.unique_local(format!("baTakeWhileFlag{suffix}"));
        let selected = self.unique_local(format!("baAsciiSelected{suffix}"));
        let finished = self.unique_local(format!("baAsciiFinished{suffix}"));
        let storage = self.unique_local(format!("baAsciiByte{suffix}"));
        let item = self.unique_local(format!("baAsciiItem{suffix}"));
        let byte_eof = self.unique_local(format!("baAsciiEof{suffix}"));
        let read_result = self.unique_local(format!("baAsciiRead{suffix}"));
        let ok_value = self.unique_local(format!("baAsciiOk{suffix}"));
        let err_value = self.unique_local(format!("baAsciiErr{suffix}"));
        let raw = self.unique_local(format!("baAsciiRaw{suffix}"));
        let skip_pass = self.unique_local(format!("baSkipWhilePass{suffix}"));
        let take_pass = self.unique_local(format!("baTakeWhilePass{suffix}"));
        let payload = self.unique_local(format!("baAsciiPayload{suffix}"));
        let option_type = format!("Option<{result_type}>");

        let mut read_lines = vec![
            format!("let {storage} = [0u8]"),
            format!("let {item}: {option_type} = .None"),
            format!("let {byte_eof}: bool = false"),
        ];
        let retry = block(&[
            format!("let {read_result} = {read_operation}(mut {object}, mut {storage}[..])"),
            format!(
                "match {read_result} {{ .Ok(n) => {{ if n == 0u64 {{ {byte_eof} = true }} else {{ let {ok_value}: {result_type} = .Ok({storage}[0u64])\n{item} = .Some({ok_value}) }} }}, .Err(e) => {{ if e.kind == .Interrupted {{ }} else {{ let {err_value}: {result_type} = .Err(e)\n{item} = .Some({err_value}) }} }} }}"
            ),
        ]);
        read_lines.push(format!(
            "while !{byte_eof} && {item} is .None {retry}"
        ));

        let mut skip_setup = Vec::new();
        let mut skip_test = self.closure(skip_predicate, &[raw.as_str()], &mut skip_setup)?;
        if !skip_setup.is_empty() {
            skip_setup.push(skip_test);
            skip_test = block(&skip_setup);
        }
        let mut take_setup = Vec::new();
        let mut take_test = self.closure(take_predicate, &[raw.as_str()], &mut take_setup)?;
        if !take_setup.is_empty() {
            take_setup.push(take_test);
            take_test = block(&take_setup);
        }

        let mut inner_lines = read_lines;
        inner_lines.extend([
            format!(
                "if {byte_eof} {{ {finished} = true }} else {{ let {raw} = match {item} {{ .Some(x) => x, .None => {{ assert false }} }}\nlet {skip_pass}: bool = if {skip_flag} {{ true }} else {{ !({skip_test}) }}\nif {skip_pass} {{ {skip_flag} = true\nlet {take_pass}: bool = {take_test}\nif {take_pass} {{ {selected} = .Some({raw})\n{finished} = true }} else {{ {take_flag} = true\n{finished} = true }} }} }}"
            ),
        ]);
        let inner_loop = format!("while !{finished} {}", block(&inner_lines));

        let mut some_lines = Vec::new();
        self.bind_pattern(item_pat, &payload, &mut some_lines)?;
        some_lines.push(self.loop_body(head.hir_id, false, body_expr)?);
        let advance = block(&[
            format!("if {take_flag} {{ break }}"),
            format!("let {selected}: {option_type} = .None"),
            format!("let {finished}: bool = false"),
            inner_loop,
            format!(
                "match {selected} {{ .Some({payload}) => {}, .None => break }}",
                block(&some_lines)
            ),
        ]);
        Ok(Some(block(&[
            format!("let {skip_flag}: bool = false"),
            format!("let {take_flag}: bool = false"),
            format!("while true {advance}"),
        ])))
    }

    // Lower the exact desugaring of `for` over an already-materialized
    // iterator whose `next` implementation is available as external MIR.
    // Collection pipelines are preferred because they are indexed; this is
    // the general stateful form and is accepted only when `into_iter` is the
    // iterator identity (the source and head types are equal) and the whole
    // state is representable. The constructor is evaluated once before the
    // loop; each iteration evaluates `Iterator::next` at the same point as
    // Rust's desugaring.
    fn machine_for_loop(
        &mut self,
        head: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        outer: &'tcx hir::Arm<'tcx>,
        scrutinee: &'tcx Expr<'tcx>,
        item_pat: &'tcx hir::Pat<'tcx>,
        body_expr: &'tcx Expr<'tcx>,
    ) -> Code {
        let PatKind::Binding(hir::BindingMode::MUT, iter_key, _, None) = outer.pat.kind else {
            return Err("machine for iterator binding".into());
        };
        let iterator_ty = crate::types::reveal_local_iterators_deep(self.tcx, self.check.expr_ty(head), 0);
        if matches!(iterator_ty.kind(), ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..)) {
            return Err("machine for iterator type".into());
        }
        let iterator_type = self.ty(iterator_ty)?;
        let next_type = self.ty(self.check.expr_ty(scrutinee))?;
        let suffix = head.hir_id.local_id.as_u32();
        let iter_name = self.unique_local(format!("baMachineIter{suffix}"));
        let next_name = self.unique_local(format!("baMachineNext{suffix}"));
        let raw = self.unique_local(format!("baMachineItem{suffix}"));
        let constructed = self.expr(source)?;
        let old = self.bindings.insert(iter_key, iter_name.clone());
        let lowered: Code = (|| {
            // rustc's for-loop desugaring calls the Iterator trait method.
            // Once the hidden opaque state type is known, resolve that method
            // against the concrete Self type and inline the mutable receiver
            // body. This is ordinary trait resolution, not a shape match.
            let mut inlined_next = None;
            let standard_machine = crate::types::std_iter_adaptor(self.tcx, iterator_ty).is_some();
            if (iterator_ty != self.check.expr_ty(head) || standard_machine)
                && let E::Call(fun, [receiver]) = scrutinee.kind
                && let E::Path(ref path) = fun.kind
                && let Res::Def(_, next_id) = self.check.qpath_res(path, fun.hir_id)
                && self.tcx.is_lang_item(next_id, crate::LangItem::IteratorNext)
            {
                let next_args = self.tcx.mk_args(&[iterator_ty.into()]);
                let (target, types) = self.resolved(next_id, next_args);
                if target != next_id {
                    if let Ok(Some(code)) =
                        self.external_mir_mut_call(target, types, scrutinee, &[receiver])
                    {
                        inlined_next = Some(code);
                    }
                }
            }
            let next_value = match inlined_next {
                Some(code) => code,
                None => self.expr(scrutinee)?,
            };
            let next_line = format!("let {next_name}: {next_type} = {next_value}");
            let mut some_lines = Vec::new();
            self.bind_pattern(item_pat, &raw, &mut some_lines)?;
            let body = self.labeled(head.hir_id, false, |this| this.expr(body_expr))?;
            some_lines.push(body);
            let match_code = format!(
                "match {next_name} {{ .Some({raw}) => {}, .None => break }}",
                block(&some_lines)
            );
            Ok(format!(
                "while true {}",
                block(&[next_line, match_code])
            ))
        })();
        if let Some(old) = old {
            self.bindings.insert(iter_key, old);
        } else {
            self.bindings.remove(&iter_key);
        }
        let loop_code = lowered?;
        Ok(block(&[
            format!("let {iter_name}: {iterator_type} = {constructed}"),
            loop_code,
        ]))
    }
}

pub(super) fn recv_item<'tcx>(
    tcx: rustc_middle::ty::TyCtxt<'tcx>,
    env: ty::TypingEnv<'tcx>,
    iterator: Ty<'tcx>,
) -> Option<Ty<'tcx>> {
    let item = tcx.get_diagnostic_item(sym::IteratorItem)?;
    tcx.try_normalize_erasing_regions(
        env,
        ty::Unnormalized::new_wip(Ty::new_projection(tcx, ty::IsRigid::No, item, [iterator])),
    )
    .ok()
}

struct StreamScan {
    callbacks: bool,
    exits: bool,
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for StreamScan {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Closure(_) => self.callbacks = true,
            E::Call(fun, _) if !matches!(e.kind, E::Struct(..)) => {
                self.callbacks |= !matches!(fun.kind, E::Path(hir::QPath::Resolved(..)));
            }
            E::Ret(_) | E::Break(..) => self.exits = true,
            // The loop's own break runs once the iterator is empty.
            E::Match(head, arms, MatchSource::ForLoopDesugar) => {
                self.visit_expr(head);
                for arm in arms {
                    if let E::Loop(body, ..) = arm.body.kind
                        && let [stmt] = body.stmts
                        && let StmtKind::Expr(next) = stmt.kind
                        && let E::Match(_, [_, some], MatchSource::ForLoopDesugar) = next.kind
                    {
                        self.visit_expr(some.body);
                    } else {
                        self.exits = true;
                    }
                }
                return;
            }
            _ => (),
        }
        hir::intravisit::walk_expr(self, e);
    }
}

// True when a top-level loop reads every item of the parameter.
fn drains(tcx: TyCtxt<'_>, id: DefId, index: usize) -> bool {
    let Some(local) = id.as_local() else {
        return false;
    };
    let body = tcx.hir_body_owned_by(local);
    let PatKind::Binding(_, key, _, None) = body.params[index].pat.kind else {
        return false;
    };
    let E::Block(block, _) = body.value.kind else {
        return false;
    };
    let mut scan = StreamScan {
        callbacks: false,
        exits: false,
    };
    scan.visit_expr(body.value);
    !scan.exits
        && block.stmts.iter().any(|stmt| {
            let (StmtKind::Expr(e) | StmtKind::Semi(e)) = stmt.kind else {
                return false;
            };
            let e = match e.kind {
                E::DropTemps(e) => e,
                _ => e,
            };
            let E::Match(head, _, MatchSource::ForLoopDesugar) = e.kind else {
                return false;
            };
            let E::Call(_, [source]) = head.kind else {
                return false;
            };
            let mut source = source;
            while let E::MethodCall(path, inner, [], _) = source.kind
                && matches!(path.ident.name.as_str(), "enumerate" | "copied" | "cloned")
            {
                source = inner;
            }
            matches!(source.kind, E::Path(hir::QPath::Resolved(_, path))
                if path.res == Res::Local(key))
        })
}

impl<'tcx> Lower<'_, 'tcx> {
    // Collecting repeat(&scalar) would diverge before calling the consumer.
    // Re-lower its single direct for loop as an infinite source, preserving
    // break, return and the consumer's own bounds checks in their positions.
    pub(super) fn repeated_stream_helper(
        &self, key: Key<'tcx>, index: usize, value: &'tcx Expr<'tcx>,
    ) -> Code {
        use crate::program::Function;
        let f = &self.program.functions[&key];
        let ty::Ref(_, item, hir::Mutability::Not) = *self.check.expr_ty(value).kind() else {
            return Err("repeated stream element".into());
        };
        if !key.is_original() || !key.id.is_local() || !item.is_integral() || wide_int(item)
            || !self.check.expr_adjustments(value).is_empty() || f.streams.len() != 1
            || !f.generics.is_empty() || f.error.is_some() || f.shared_view_input.is_some()
            || !f.effects.needs.is_empty() || f.caller_context.is_some() || f.todo.is_some()
        {
            return Err("unsupported repeated stream".into());
        }
        let body = self.tcx.hir_body_owned_by(key.id.expect_local());
        let E::Block(b, None) = body.value.kind else { return Err("repeated stream body".into()) };
        let PatKind::Binding(hir::BindingMode::NONE, local, _, None) = body.params[index].pat.kind else {
            return Err("repeated stream parameter".into());
        };
        let mut inner = Lower::new(self.program, key);
        if inner.local_use_count(b, local) != 1 {
            return Err("repeated stream reuse".into());
        }
        inner.repeat_input = Some(local);
        let code = inner.expr(body.value)?;
        if inner.repeat_input.is_some() || inner.request.is_some() || inner.blocked.is_some()
            || !inner.calls.is_empty() || !inner.operations.is_empty()
        {
            return Err("repeated stream must feed a direct loop".into());
        }
        let mut params = f.params.clone();
        params[index].1 = self.ty(item)?;
        let helper = Function {
            name: format!("baRepeated_{}", f.name),
            params,
            output: f.output.clone(),
            effects: f.effects.clone(),
            owned: f.owned.clone(),
            ..Function::default()
        };
        let declaration = helper.code(&inner.wrap_prologue(code), false, true, None, false);
        self.program.types.witness_declarations.borrow_mut().insert(helper.name.clone(), declaration);
        Ok(helper.name)
    }
}
