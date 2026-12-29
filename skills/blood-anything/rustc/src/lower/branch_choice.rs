//! Atomic operations through a proven two-variant branch projection
//! (`match side { V1 => &mut self.f1, V2 => &mut self.f2 }`). The packed
//! rows encode each child. A scoped reborrow restores the selected rows
//! after the final use, before the parent can be observed again.
use super::*;
use crate::program::BranchChoice;
use hir::intravisit::{self, Visitor};

// Only direct calls on the materialized child with scalar or unit results
// can use the loan. In particular, no alias can outlive the last such call.
struct UseScan<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a rustc_middle::ty::TypeckResults<'tcx>,
    key: hir::HirId,
    owner: hir::HirId,
    used: bool,
    escapes: bool,
    interrupted: bool,
}

impl<'tcx> Visitor<'tcx> for UseScan<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            E::MethodCall(_, receiver, args, _)
                if matches!(receiver.kind, E::Path(ref path)
                    if self.check.qpath_res(path, receiver.hir_id) == Res::Local(self.key)) =>
            {
                self.used = true;
                let result = self.check.expr_ty(expr);
                self.escapes |= !result.is_primitive() && !result.is_unit();
                for arg in args {
                    self.visit_expr(arg);
                }
                return;
            }
            E::Closure(closure) => {
                for capture in self.tcx.closure_captures(closure.def_id) {
                    let root = capture.get_root_variable();
                    self.escapes |= root == self.key;
                    self.interrupted |= root == self.owner;
                }
                return;
            }
            E::Path(ref path) => {
                let res = self.check.qpath_res(path, expr.hir_id);
                self.escapes |= res == Res::Local(self.key);
                self.interrupted |= res == Res::Local(self.owner);
            }
            E::Ret(..) | E::Break(..) | E::Continue(..) => self.interrupted = true,
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

struct RowsUseScan<'a, 'tcx> {
    check: &'a rustc_middle::ty::TypeckResults<'tcx>,
    key: hir::HirId,
    uses: usize,
    closure_escape: bool,
    early_exit: bool,
    depth: usize,
}

impl<'v> Visitor<'v> for RowsUseScan<'_, '_> {
    fn visit_expr(&mut self, expr: &'v Expr<'v>) {
        if let E::Path(ref path) = expr.kind
            && self.check.qpath_res(path, expr.hir_id) == Res::Local(self.key)
        {
            self.uses += 1;
            if self.depth > 0 {
                self.closure_escape = true;
            }
        }
        if matches!(expr.kind, E::Ret(..) | E::Break(..)) {
            self.early_exit = true;
        }
        if matches!(expr.kind, E::Closure(..)) {
            self.depth += 1;
            intravisit::walk_expr(self, expr);
            self.depth -= 1;
            return;
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'b, 'tcx> Lower<'b, 'tcx> {
    // A method call of the shape `receiver.projection(selector)` where the
    // callee body is the proven branch projection.
    pub(super) fn erased_box_local(&self, expr: &Expr<'tcx>) -> bool {
        matches!(expr.kind, E::Path(ref path)
            if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(key)
                if self.erased_boxes.contains(&key)))
    }

    pub(super) fn branch_choice_projection(
        &self,
        expr: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, BranchChoice)> {
        let E::MethodCall(_, receiver, args, _) = expr.kind else {
            return None;
        };
        let [selector] = args else {
            return None;
        };
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        let function = self
            .program
            .functions
            .get(&crate::program::Key::original(id))?;
        let pairs = function.branch_choice.as_ref()?;
        Some((receiver, selector, pairs.clone()))
    }

    // Whether the expression is the combined take+unwrap shape: the blood
    // value is the bare struct while the Rust type is the box, so typed let
    // annotations would mismatch and blood must infer instead.
    pub(super) fn branch_take_unwrap_shape(&self, e: &Expr<'tcx>) -> bool {
        let E::MethodCall(_, take_call, [], _) = e.kind else {
            return false;
        };
        let Some(unwrap_id) = self.check.type_dependent_def_id(e.hir_id) else {
            return false;
        };
        if !self.real_option_method(unwrap_id, "unwrap") {
            return false;
        }
        let E::MethodCall(_, inner, [], _) = take_call.kind else {
            return false;
        };
        let Some(take_id) = self.check.type_dependent_def_id(take_call.hir_id) else {
            return false;
        };
        if !self.real_option_method(take_id, "take") {
            return false;
        }
        self.branch_choice_projection(inner).is_some()
    }

    // The method must be the real core Option one: a user method named
    // take or unwrap on another type can carry arbitrary effects.
    fn real_option_method(&self, id: DefId, name: &str) -> bool {
        self.tcx.item_name(id).as_str() == name && self.program.types.is_option_method(id)
    }

    // Rust evaluates the receiver before the selector, but the conditional
    // emission matches on the selector first. The reordering is exact only
    // when the receiver is an inert place: a plain local or its builtin
    // dereferences, with no overloaded deref or call that could observe.
    pub(super) fn inert_place(&self, expr: &Expr<'tcx>) -> bool {
        if self
            .check
            .expr_adjustments(expr)
            .iter()
            .any(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
        {
            return false;
        }
        match expr.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Unary(UnOp::Deref, inner) => {
                self.check.type_dependent_def_id(expr.hir_id).is_none() && self.inert_place(inner)
            }
            E::Field(base, _) => {
                self.check.expr_adjustments(expr).iter().all(|adj| {
                    !matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                }) && self.inert_place(base)
            }
            E::DropTemps(inner) | E::Use(inner, _) => self.inert_place(inner),
            _ => false,
        }
    }

    pub(super) fn branch_loan_end(
        &self,
        block: &'tcx hir::Block<'tcx>,
        start: usize,
        key: hir::HirId,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<usize, String> {
        let mut scan = UseScan {
            tcx: self.tcx,
            check: self.check.raw,
            key,
            owner: self.place_root(receiver).ok_or("branch loan owner")?,
            used: false,
            escapes: false,
            interrupted: false,
        };
        let mut end = None;
        for (index, stmt) in block.stmts.iter().enumerate().skip(start + 1) {
            scan.used = false;
            scan.visit_stmt(stmt);
            if scan.escapes {
                return Err("branch scoped loan escapes".into());
            }
            if scan.used {
                // Writeback happens at a statement boundary. Even an owner
                // access later in the same statement would see empty rows.
                if scan.interrupted {
                    return Err("branch scoped loan interrupted".into());
                }
                end = Some(index + 1);
            }
        }
        if let Some(tail) = block.expr {
            scan.used = false;
            scan.visit_expr(tail);
            if scan.used || scan.escapes {
                return Err("branch scoped loan escapes".into());
            }
        }
        end.ok_or_else(|| "branch scoped loan without uses".into())
    }

    // `receiver.projection(selector).as_mut().unwrap()` binds the branch
    // content as a scoped mutable borrow. The same atomic extraction as
    // take applies, but the content must return to the owner before the
    // owner becomes observable again: callers emit the writeback after the
    // binding's last use. Option::as_mut on the projection result is the
    // real core method, and the projection itself is proven as everywhere.
    pub(super) fn branch_scoped_loan_shape(
        &self,
        init: &Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, BranchChoice)> {
        let E::MethodCall(_, as_mut_call, [], _) = init.kind else {
            return None;
        };
        let unwrap_id = self.check.type_dependent_def_id(init.hir_id)?;
        if !self.real_option_method(unwrap_id, "unwrap") {
            return None;
        }
        let E::MethodCall(_, projection, [], _) = as_mut_call.kind else {
            return None;
        };
        let as_mut_id = self.check.type_dependent_def_id(as_mut_call.hir_id)?;
        if !self.real_option_method(as_mut_id, "as_mut") {
            return None;
        }
        self.branch_choice_projection(projection)
    }

    // The conditional writeback packing the content back into the owner.
    pub(super) fn branch_scoped_writeback(
        &mut self,
        hir_serial: u32,
        name: &str,
        receiver: &'tcx Expr<'tcx>,
        selector_name: &str,
        pairs: &BranchChoice,
    ) -> Code {
        let node = self.check.expr_ty_adjusted(receiver).peel_refs();
        let item = self.tree_item(node)?;
        let tree = self
            .program
            .types
            .binary_trees
            .get(
                &node
                    .ty_adt_def()
                    .ok_or("branch writeback of a non-tree")?
                    .did(),
            )
            .ok_or("branch writeback of a non-tree")?;
        let base = self.branch_receiver(receiver)?;
        let sel = selector_name.to_string();
        let packed = self.unique_local(format!("baBranchRepack{hir_serial}"));
        let mut arms = Vec::new();
        for (variant, field) in pairs {
            arms.push(format!(
                ".{variant} => {{ ({base}).{field} = {packed} }}",
                variant = variant,
                field = ident(field),
            ));
        }
        let pack = &tree.pack;
        Ok(block(&[
            format!(
                "let {packed} = {pack}<{item}>(move Option<std.Box<{}>>.Some(std.Box.new({name})))",
                self.ty(node)?,
            ),
            format!("match {sel} {{ {}, {} }}", arms[0], arms[1]),
            "()".into(),
        ]))
    }

    // Emit the projection receiver. A builtin Box autoderef adjustment on
    // it denotes the boxed content in Rust; the materialized representation
    // is already the content, so the box-copy path must not fire.
    pub(super) fn branch_receiver(&mut self, receiver: &'tcx Expr<'tcx>) -> Code {
        if !self.inert_place(receiver) {
            return Err("branch projection receiver with effects".into());
        }
        let previous = std::mem::replace(&mut self.suppress_box_copy, true);
        let base = self.expr(receiver);
        self.suppress_box_copy = previous;
        base
    }

    // `receiver.projection(selector).take().unwrap()` materializes the
    // branch content as a bare struct value: the box is pure indirection
    // here and blood cannot project mutably inside one, so the affine
    // take/rewrap erases it exactly. Intercepted at the unwrap call so the
    // intermediate Option never types the chain.
    pub(super) fn branch_choice_take_unwrap(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, take_call, [], _) = e.kind else {
            return None;
        };
        let unwrap_id = self.check.type_dependent_def_id(e.hir_id)?;
        if !self.real_option_method(unwrap_id, "unwrap") {
            return None;
        }
        let E::MethodCall(_, inner, [], _) = take_call.kind else {
            return None;
        };
        let take_id = self.check.type_dependent_def_id(take_call.hir_id)?;
        if !self.real_option_method(take_id, "take") {
            return None;
        }
        let (receiver, selector, pairs) = self.branch_choice_projection(inner)?;
        Some(
            self.expr(selector)
                .and_then(|sel| self.branch_take_unwrap_emission(e, receiver, &sel, &pairs)),
        )
    }

    // `receiver.projection(selector).is_none()` / `.is_some()` observes the
    // branch presence without extracting: rows empty is exactly the None
    // branch. The selector is evaluated once in the single match, and the
    // guard does not disturb the owner, so no writeback is needed.
    pub(super) fn branch_choice_presence(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, inner, [], _) = e.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        let positive = if self.real_option_method(id, "is_none") {
            false
        } else if self.real_option_method(id, "is_some") {
            true
        } else {
            return None;
        };
        let (receiver, selector, pairs) = self.branch_choice_projection(inner)?;
        Some((|this: &mut Self| {
            let sel = this.expr(selector)?;
            let base = this.branch_receiver(receiver)?;
            let mut arms = Vec::new();
            for (variant, field) in pairs.iter() {
                let test = if positive { "!= 0u64" } else { "== 0u64" };
                arms.push(format!(
                    ".{variant} => ({base}).{field}.len() {test}",
                    variant = variant,
                    field = ident(field),
                ));
            }
            Ok(format!("match {sel} {{ {}, {} }}", arms[0], arms[1]))
        })(self))
    }

    // `rows_param.is_some()` / `.is_none()` on a rows-represented place:
    // the empty rows vector is exactly the absent branch, so the presence
    // test is a length comparison with no extraction and no writeback.
    pub(super) fn rows_option_presence(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, receiver, [], _) = e.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        let positive = if self.real_option_method(id, "is_none") {
            false
        } else if self.real_option_method(id, "is_some") {
            true
        } else {
            return None;
        };
        if !self.rows_represented_place(receiver) {
            return None;
        }
        Some((|this: &mut Self| {
            let place = this.expr(receiver)?;
            let test = if positive { "!= 0u64" } else { "== 0u64" };
            Ok(format!("({place}).len() {test}"))
        })(self))
    }

    pub(super) fn branch_take_unwrap_emission(
        &mut self,
        e: &Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        sel: &str,
        pairs: &BranchChoice,
    ) -> Code {
        let node = self.check.expr_ty_adjusted(receiver).peel_refs();
        let item = self.tree_item(node)?;
        let base = self.branch_receiver(receiver)?;
        let tree = self
            .program
            .types
            .binary_trees
            .get(
                &node
                    .ty_adt_def()
                    .ok_or("branch extraction of a non-tree")?
                    .did(),
            )
            .ok_or("branch extraction of a non-tree")?;
        let open = &tree.open;
        let rows = self.unique_local(format!("baBranchRows{}", e.hir_id.local_id.as_u32()));
        let opt = self.unique_local(format!("baBranchOpt{}", e.hir_id.local_id.as_u32()));
        let mut arms = Vec::new();
        for (variant, field) in pairs {
            arms.push(format!(
                ".{variant} => std.mem.replace(mut ({base}).{field}, [])",
                variant = variant,
                field = ident(field),
            ));
        }
        Ok(block(&[
            format!("let {rows} = match {sel} {{ {}, {} }}", arms[0], arms[1]),
            format!("let {opt} = {open}<{item}>(mut {rows})"),
            format!(
                "match {opt} {{ .Some(baBoxed) => baBoxed.take(), .None => {{ assert false }} }}"
            ),
        ]))
    }

    // `receiver.projection(selector).take()` extracts the branch rows and
    // materializes them. Extraction is atomic: std.mem.replace swaps the
    // rows with the empty vector in one step, so even a later observable
    // panic (unwrap on the empty branch) sees exactly the state Rust would
    // after its own take.
    pub(super) fn branch_choice_take(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::MethodCall(_, inner, [], _) = e.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(e.hir_id)?;
        if !self.real_option_method(id, "take") {
            return None;
        }
        let (receiver, selector, pairs) = self.branch_choice_projection(inner)?;
        Some(self.branch_take_emission(e, receiver, selector, &pairs))
    }

    fn branch_take_emission(
        &mut self,
        e: &Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        selector: &'tcx Expr<'tcx>,
        pairs: &BranchChoice,
    ) -> Code {
        let sel = self.expr(selector)?;
        let node = self.check.expr_ty_adjusted(receiver).peel_refs();
        let item = self.tree_item(node)?;
        let tree = self
            .program
            .types
            .binary_trees
            .get(&node.ty_adt_def().ok_or("branch take of a non-tree")?.did())
            .ok_or("branch take of a non-tree")?;
        let open = &tree.open;
        let base = self.branch_receiver(receiver)?;
        let mut arms = Vec::new();
        for (variant, field) in pairs {
            let rows = self.unique_local(format!("baBranchRows{}", e.hir_id.local_id.as_u32()));
            arms.push(format!(
                ".{variant} => {{ let {rows} = std.mem.replace(mut ({base}).{field}, [])\n{open}<{item}>(mut {rows}) }}",
                variant = variant,
                field = ident(field),
            ));
        }
        Ok(format!("match {sel} {{ {}, {} }}", arms[0], arms[1]))
    }

    // `*receiver.projection(selector) = value` replaces the branch rows with
    // the packed value. The pack consumes the materialized value exactly
    // once, and the conditional assignment is a single-step write.
    pub(super) fn branch_choice_assignment(
        &mut self,
        x: &'tcx Expr<'tcx>,
        y: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::Unary(UnOp::Deref, inner) = x.kind else {
            return None;
        };
        let mut inner = inner;
        while let E::DropTemps(temp) | E::Use(temp, _) = inner.kind {
            inner = temp;
        }
        let (receiver, selector, pairs) = self.branch_choice_projection(inner)?;
        Some(self.branch_assign_emission(x, y, receiver, selector, &pairs))
    }

    fn branch_assign_emission(
        &mut self,
        x: &Expr<'tcx>,
        y: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        selector: &'tcx Expr<'tcx>,
        pairs: &BranchChoice,
    ) -> Code {
        let sel = self.expr(selector)?;
        let node = self.check.expr_ty_adjusted(receiver).peel_refs();
        let item = self.tree_item(node)?;
        let tree = self
            .program
            .types
            .binary_trees
            .get(
                &node
                    .ty_adt_def()
                    .ok_or("branch assignment of a non-tree")?
                    .did(),
            )
            .ok_or("branch assignment of a non-tree")?;
        let pack = &tree.pack;
        let base = self.branch_receiver(receiver)?;
        // A `Some(boxed)` construction assigns a materialized node: the
        // local is the bare struct because blood cannot project into a box,
        // so the box wrapper is rebuilt exactly here.
        let mut reboxed = false;
        let value = if let E::Call(fun, [arg]) = y.kind
            && self.check.expr_ty(arg).is_box()
            && let E::Path(ref path) = fun.kind
            && matches!(
                self.check.qpath_res(path, fun.hir_id),
                Res::Def(hir::def::DefKind::Ctor(..), _)
            ) {
            // Only a proven erased local reboxes: a real Box value already
            // is a blood box and wrapping it again would double the layer.
            if !self.erased_box_local(arg) {
                return Err("branch assignment of non-erased box".into());
            }
            reboxed = true;
            format!("std.Box.new({})", self.expr(arg)?)
        } else {
            self.expr(y)?
        };
        let value = if reboxed {
            format!("Option<std.Box<{}>>.Some({value})", self.ty(node)?)
        } else {
            value
        };
        let packed = self.unique_local(format!("baBranchPack{}", x.hir_id.local_id.as_u32()));
        let mut arms = Vec::new();
        for (variant, field) in pairs {
            arms.push(format!(
                ".{variant} => {{ ({base}).{field} = {packed} }}",
                variant = variant,
                field = ident(field),
            ));
        }
        Ok(block(&[
            format!("let {packed} = {pack}<{item}>(move {value})"),
            format!("match {sel} {{ {}, {} }}", arms[0], arms[1]),
            "()".into(),
        ]))
    }

    pub(super) fn rows_assign_place(&self, place: &Expr<'tcx>) -> bool {
        let mut current = place;
        loop {
            match current.kind {
                E::Unary(UnOp::Deref, inner) => current = inner,
                E::Field(base, field) => {
                    let node = self.check.expr_ty_adjusted(base).peel_refs();
                    if self.program.types.binary_edge(node, field.name).is_some() {
                        return true;
                    }
                    current = base;
                }
                E::Path(ref path) => {
                    let Res::Local(binding) = self.check.qpath_res(path, current.hir_id) else {
                        return false;
                    };
                    let Some(local) = self.id.as_local() else {
                        return false;
                    };
                    let body = self.tcx.hir_body_owned_by(local);
                    let Some((index, _)) = body.params.iter().enumerate().find(|(_, param)| {
                        matches!(param.pat.kind, hir::PatKind::Binding(_, id, _, _) if id == binding)
                    }) else {
                        return false;
                    };
                    let sig = self.tcx.fn_sig(self.id).skip_binder();
                    let Some(input) = sig.inputs().skip_binder().get(index) else {
                        return false;
                    };
                    return self.program.types.branch_rows_mut(*input).is_some();
                }
                _ => return false,
            }
        }
    }

    fn proven_reassignment_exits(&self, block: &'tcx hir::Block<'tcx>, root: hir::HirId) -> bool {
        fn wholesale<'t>(check: &ty::TypeckResults<'t>, expr: &Expr<'t>, root: hir::HirId) -> bool {
            let E::Assign(target, _, _) = expr.kind else {
                return false;
            };
            let inner = if let E::Unary(UnOp::Deref, inner) = target.kind {
                inner
            } else {
                target
            };
            matches!(inner.kind, E::Path(ref path)
                if check.qpath_res(path, inner.hir_id) == Res::Local(root))
        }
        struct Proof<'r, 't> {
            check: &'r ty::TypeckResults<'t>,
            root: hir::HirId,
            bad: bool,
        }
        impl<'v, 'r> intravisit::Visitor<'v> for Proof<'r, 'v> {
            fn visit_block(&mut self, block: &'v hir::Block<'v>) {
                if self.bad {
                    return;
                }
                let mut index = 0;
                while index < block.stmts.len() {
                    let stmt = &block.stmts[index];
                    let expr = match stmt.kind {
                        hir::StmtKind::Expr(e) | hir::StmtKind::Semi(e) => e,
                        hir::StmtKind::Let(let_stmt) => {
                            if let Some(init) = let_stmt.init {
                                self.visit_expr(init);
                            }
                            if let Some(els) = let_stmt.els {
                                self.visit_block(els);
                            }
                            index += 1;
                            continue;
                        }
                        hir::StmtKind::Item(_) => {
                            index += 1;
                            continue;
                        }
                    };
                    if wholesale(self.check, expr, self.root) {
                        // The very next statement (or the block tail) must be
                        // the return: then the writeback is dead on this path
                        // and everything after is unreachable.
                        let following = if index + 1 < block.stmts.len() {
                            match block.stmts[index + 1].kind {
                                hir::StmtKind::Expr(e) | hir::StmtKind::Semi(e) => Some(e),
                                _ => None,
                            }
                        } else {
                            block.expr
                        };
                        if following.is_some_and(|next| matches!(next.kind, E::Ret(..))) {
                            return;
                        }
                        self.bad = true;
                        return;
                    }
                    if matches!(expr.kind, E::Ret(..) | E::Break(..) | E::Continue(..)) {
                        self.bad = true;
                        return;
                    }
                    self.visit_expr(expr);
                    if self.bad {
                        return;
                    }
                    index += 1;
                }
                if let Some(tail) = block.expr {
                    if matches!(tail.kind, E::Ret(..) | E::Break(..) | E::Continue(..))
                        || wholesale(self.check, tail, self.root)
                    {
                        self.bad = true;
                        return;
                    }
                    self.visit_expr(tail);
                }
            }
            fn visit_expr(&mut self, expr: &'v Expr<'v>) {
                if self.bad {
                    return;
                }
                match expr.kind {
                    E::Closure(_) => return,
                    E::Ret(..) | E::Break(..) | E::Continue(..) => {
                        self.bad = true;
                        return;
                    }
                    _ => {}
                }
                if wholesale(self.check, expr, self.root) {
                    // a reassignment nested inside an expression has no
                    // provable ordering against the writeback
                    self.bad = true;
                    return;
                }
                intravisit::walk_expr(self, expr);
            }
        }
        let mut proof = Proof { check: self.check.raw, root, bad: false };
        proof.visit_block(block);
        !proof.bad
    }

    pub(super) fn scan_local_block(
        &self,
        key: hir::HirId,
        block: &'tcx hir::Block<'tcx>,
    ) -> (usize, bool, bool) {
        let mut scan = RowsUseScan {
            check: self.check.raw,
            key,
            uses: 0,
            closure_escape: false,
            early_exit: false,
            depth: 0,
        };
        intravisit::walk_block(&mut scan, block);
        (scan.uses, scan.closure_escape, scan.early_exit)
    }

    pub(super) fn is_alias_of(&self, init: &Expr<'tcx>, key: hir::HirId) -> bool {
        match init.kind {
            E::Path(ref path) => {
                self.check.qpath_res(path, init.hir_id) == Res::Local(key)
            }
            E::AddrOf(_, _, inner) | E::Unary(UnOp::Deref, inner) => self.is_alias_of(inner, key),
            _ => false,
        }
    }

    pub(super) fn scan_local_uses(&self, key: hir::HirId, expr: &Expr<'tcx>) -> (usize, bool, bool) {
        let mut scan = RowsUseScan {
            check: self.check.raw,
            key,
            uses: 0,
            closure_escape: false,
            early_exit: false,
            depth: 0,
        };
        scan.visit_expr(expr);
        (scan.uses, scan.closure_escape, scan.early_exit)
    }

    pub(super) fn branch_rows_if_let(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::If(cond, then, Some(otherwise)) = e.kind else {
            return None;
        };
        let E::Let(binding) = cond.kind else {
            return None;
        };
        // The payload binding may be by-value mutable (`Some(mut node)`):
        // the materialized struct is a plain local and mutating it in place
        // is exactly the writeback discipline.
        let key = (|| {
            let inner = self.some_payload(binding.pat)?;
            let PatKind::Binding(mode, key, _, None) = inner.kind else {
                return None;
            };
            if mode == hir::BindingMode::NONE
                || matches!(mode, hir::BindingMode(hir::ByRef::No, hir::Mutability::Mut))
            {
                Some(key)
            } else {
                None
            }
        })()?;
        let rows_ty = self.check.expr_ty(binding.init);
        let (tree, item) = self.program.types.branch_rows(rows_ty)?;
        let E::Block(then_block, _) = then.kind else {
            return None;
        };
        let E::Block(else_block, _) = otherwise.kind else {
            return None;
        };
        // The scrutinee place must genuinely store rows: a rows parameter or
        // a binary edge projection. Materialized option locals or shared
        // borrows of the same type keep their own representation.
        let scrutinee_place = if let E::MethodCall(_, receiver, [], _) = binding.init.kind {
            receiver
        } else {
            binding.init
        };
        if !self.rows_assign_place(scrutinee_place) {
            return None;
        }
        // An owned `tree.take()` scrutinee empties the place up front: the
        // extraction is the same atomic replace, but the node is consumed by
        // the arms and no automatic writeback happens. The arms restore the
        // place through their own assignments, exactly as in Rust.
        if let E::MethodCall(_, receiver, [], _) = binding.init.kind
            && let Some(method) = self.check.type_dependent_def_id(binding.init.hir_id)
            && self.is_option_method(method)
            && self.tcx.item_name(method) == rustc_span::Symbol::intern("take")
            && self.inert_place(receiver)
        {
            return Some(self.branch_rows_if_let_emission(
                e, receiver, key, tree, item, then_block, else_block, false,
            ));
        }
        // The plain form only applies when the scrutinee genuinely is the
        // rows place itself. A call result of the same option type is a
        // materialized value and must not be extracted as rows.
        if !matches!(binding.init.kind, E::Path(_) | E::Unary(UnOp::Deref, _) | E::Field(..)) {
            return None;
        }
        Some(self.branch_rows_if_let_emission(e, binding.init, key, tree, item, then_block, else_block, true))
    }

    fn branch_rows_if_let_emission(
        &mut self,
        e: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        key: hir::HirId,
        tree: &crate::types::BinaryTree,
        item: Ty<'tcx>,
        then_block: &'tcx hir::Block<'tcx>,
        else_block: &'tcx hir::Block<'tcx>,
        writeback: bool,
    ) -> Code {
        let serial = e.hir_id.local_id.as_u32();
        let place = if self.inert_place(init) {
            self.expr(init)?
        } else {
            return Err("branch rows scrutinee with effects".into());
        };
        let item_text = self.ty(item)?;
        let rows = self.unique_local(format!("baIfRows{serial}"));
        let opt = self.unique_local(format!("baIfOpt{serial}"));
        let open = &tree.open;
        let pack = &tree.pack;
        let node_name = self.local_name(key);
        // The writeback type is built from the scrutinee's node type, which
        // is the same type the pack helper consumes.
        let boxed_ty = match self.check.expr_ty(init).peel_refs().kind() {
            ty::Adt(_, args) => args.type_at(0),
            _ => return Err("branch rows scrutinee type".into()),
        };
        let boxed_text = self.ty(boxed_ty)?;
        self.erased_boxes.insert(key);
        // In the writeback form the rows place stays empty until the
        // restoration at the end of the arm. An early exit inside the arm
        // would skip it while the caller still observes the place through
        // the mutable parameter writeback, so the shape is rejected. The
        // owned take form has no restoration obligation: the place is
        // emptied exactly as in Rust and the arms manage it explicitly.
        if writeback {
            let (_, closure_escape, _) = self.scan_local_block(key, then_block);
            if closure_escape {
                return Err("branch rows extraction with unproven exit".into());
            }
            // Positive structural proof: every wholesale reassignment of the
            // extracted place inside the arm must be immediately followed by
            // a return statement in the same block (making the writeback dead
            // on exactly that path), and every exit anywhere in the arm must
            // be such a following return. A reassignment that falls through
            // would be overwritten by the writeback; an exit without
            // reassignment would leave the caller observing the empty place.
            if let Some(root) = self.place_root(init) {
                if !self.proven_reassignment_exits(then_block, root) {
                    return Err("branch rows extraction with unproven exit".into());
                }
            }
            // The original place is emptied for the whole arm and restored
            // only at the end. Rust's NLL still allows reassigning or reading
            // it once the node borrow dies, but the writeback would overwrite
            // the reassignment and a read would observe the empty rows:
            // every access to the place root inside the arm is rejected
            // unless an exact proof is implemented.
            if let Some(root) = self.place_root(init) {
                // Only the Some arm borrows the node: the None arm observes
                // the empty rows exactly as Rust observes the none place,
                // and reassigning it wholesale is the same shape in both.
                // Inside the Some arm a wholesale reassignment is the one
                // access the dominance proof can cover; every read of the
                // place root would observe the emptied rows and is rejected.
                struct ReadScan<'r, 't> {
                    check: &'r ty::TypeckResults<'t>,
                    types: &'r crate::types::Types<'t>,
                    tcx: ty::TyCtxt<'t>,
                    root: hir::HirId,
                    reads: usize,
                    reassign_depth: usize,
                    closure_depth: usize,
                    exemptions: usize,
                }
                impl<'v, 'r> ReadScan<'r, '_> {
                    // The take+unwrap of the extraction root inside the
                    // wholesale reassignment value is the node substitution,
                    // not a read of the emptied place.
                    fn exempted_take(&self, expr: &Expr<'v>) -> bool {
                        if self.reassign_depth == 0 || self.closure_depth > 0 {
                            return false;
                        }
                        let E::MethodCall(_, take_call, [], _) = expr.kind else {
                            return false;
                        };
                        let real = |id: DefId, name: &str| {
                            self.types.is_option_method(id)
                                && self.tcx.item_name(id).as_str() == name
                        };
                        let Some(unwrap_id) = self.check.type_dependent_def_id(expr.hir_id) else {
                            return false;
                        };
                        if !real(unwrap_id, "unwrap") {
                            return false;
                        }
                        let E::MethodCall(_, receiver, [], _) = take_call.kind else {
                            return false;
                        };
                        let Some(take_id) = self.check.type_dependent_def_id(take_call.hir_id) else {
                            return false;
                        };
                        if !real(take_id, "take") {
                            return false;
                        }
                        let inner = if let E::Unary(UnOp::Deref, inner) = receiver.kind {
                            inner
                        } else {
                            receiver
                        };
                        matches!(inner.kind, E::Path(ref path)
                            if self.check.qpath_res(path, inner.hir_id) == Res::Local(self.root))
                    }
                }
                impl<'v, 'r> intravisit::Visitor<'v> for ReadScan<'r, 'v> {
                    fn visit_expr(&mut self, expr: &'v Expr<'v>) {
                        if matches!(expr.kind, E::Closure(_)) {
                            self.closure_depth += 1;
                            intravisit::walk_expr(self, expr);
                            self.closure_depth -= 1;
                            return;
                        }
                        if self.exempted_take(expr) {
                            self.exemptions += 1;
                            return;
                        }
                        if let E::Assign(target, value, _) = expr.kind {
                            // the target place is written, not read: scan the
                            // value itself but skip the target's root read
                            let inner = if let E::Unary(UnOp::Deref, inner) = target.kind {
                                inner
                            } else {
                                target
                            };
                            let wholesale = matches!(inner.kind, E::Path(ref path)
                                if self.check.qpath_res(path, inner.hir_id) == Res::Local(self.root));
                            if wholesale {
                                self.reassign_depth += 1;
                            }
                            self.visit_expr(value);
                            if wholesale {
                                self.reassign_depth -= 1;
                            }
                            if !wholesale {
                                intravisit::walk_expr(self, target);
                            }
                            return;
                        }
                        if let E::Path(ref path) = expr.kind
                            && self.check.qpath_res(path, expr.hir_id) == Res::Local(self.root)
                        {
                            self.reads += 1;
                        }
                        intravisit::walk_expr(self, expr);
                    }
                }
                let mut scan = ReadScan { check: self.check.raw, types: &self.program.types, tcx: self.tcx, root, reads: 0, reassign_depth: 0, closure_depth: 0, exemptions: 0 };
                intravisit::walk_block(&mut scan, then_block);
                if scan.reads > 0 || scan.exemptions > 1 {
                    return Err("branch rows place accessed during extraction".into());
                }
            }
        }
        let mut some_lines = vec![
            format!("let {node_name} = baBoxed.take()"),
        ];
        let saved_extraction = self.rows_extraction.clone();
        if writeback
            && let Some(root) = self.place_root(init)
        {
            self.rows_extraction = Some((root, node_name.clone()));
        }
        some_lines.extend(self.statement_lines(then_block).map_err(|cause| {
            format!("then statements: {cause}")
        })?);
        // The arm value is captured before the restoration: the writeback
        // consumes the node, so a tail that still uses it is rejected rather
        // than lowered into a use-after-move.
        let then_tail = if let Some(tail) = then_block.expr {
            if writeback {
                let mut scan = RowsUseScan {
                    check: self.check.raw,
                    key,
                    uses: 0,
                    closure_escape: false,
                    early_exit: false,
                    depth: 0,
                };
                intravisit::Visitor::visit_expr(&mut scan, tail);
                if scan.uses > 0 {
                    return Err("branch rows tail uses the consumed node".into());
                }
            }
            Some(self.expr(tail).map_err(|cause| {
                format!("then tail: {cause}")
            })?)
        } else {
            None
        };
        if writeback {
            let result = self.unique_local(format!("baArmResult{serial}"));
            let has_tail = then_tail.is_some();
            if let Some(tail_text) = then_tail {
                some_lines.push(format!("let {result} = {tail_text}"));
            }
            some_lines.push(format!(
                "{place} = {pack}<{item_text}>(move Option<{boxed_text}>.Some(std.Box.new({node_name})))"
            ));
            if has_tail {
                some_lines.push(result);
            } else {
                some_lines.push("()".into());
            }
        } else if let Some(tail_text) = then_tail {
            some_lines.push(tail_text);
        } else {
            some_lines.push("()".into());
        }
        self.rows_extraction = saved_extraction;
        let mut none_lines = self.statement_lines(else_block).map_err(|cause| {
            format!("else statements: {cause}")
        })?;
        if writeback {
            let (_, closure_escape, early_exit) = self.scan_local_block(key, else_block);
            if early_exit || closure_escape {
                return Err("branch rows extraction with unproven exit".into());
            }
        }
        if let Some(tail) = else_block.expr {
            none_lines.push(self.expr(tail)?);
        } else {
            none_lines.push("()".into());
        }
        let some_body = some_lines.join("
");
        let none_body = none_lines.join("
");
        Ok(block(&[
            format!("let {rows} = std.mem.replace(mut {place}, [])"),
            format!("let {opt} = {open}<{item_text}>(mut {rows})"),
            format!("match {opt} {{ .Some(baBoxed) => {{ {some_body} }}, .None => {{ {none_body} }} }}"),
        ]))
    }

    pub(super) fn extraction_take_unwrap(&mut self, e: &'tcx Expr<'tcx>) -> Option<Code> {
        let (root, node_name) = self.rows_extraction.clone()?;
        let E::MethodCall(_, take_call, [], _) = e.kind else {
            return None;
        };
        let unwrap_id = self.check.type_dependent_def_id(e.hir_id)?;
        if !self.real_option_method(unwrap_id, "unwrap") {
            return None;
        }
        let E::MethodCall(_, receiver, [], _) = take_call.kind else {
            return None;
        };
        let take_id = self.check.type_dependent_def_id(take_call.hir_id)?;
        if !self.real_option_method(take_id, "take") {
            return None;
        }
        if self.place_root(receiver) != Some(root) {
            return None;
        }
        let node_ty = self.check.expr_ty(e).peel_refs();
        if !matches!(node_ty.kind(), ty::Adt(def, _) if def.is_box()) {
            return None;
        }
        Some((|this: &mut Self| {
            Ok(format!("std.Box.new({node_name})"))
        })(self))
    }
}
