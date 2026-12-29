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

    // A loan is an owned slot plus the information required to restore
    // it. The parent is inaccessible until the caller repacks the slot.
    pub(crate) fn branch_choice_body(&mut self, pairs: &BranchChoice) -> Code {
        let function = &self.program.functions[&self.key];
        let owner = &function.params[0].0;
        let selector = &function.params[1].0;
        let ty = normalized_signature(self.tcx, self.key)?.inputs()[0].peel_refs();
        let tree = self.program.types.binary_trees
            .get(&ty.ty_adt_def().ok_or("branch receiver")?.did())
            .ok_or("branch receiver")?;
        let item = self.tree_item(ty)?;
        let mut arms = Vec::new();
        for (index, (variant, field)) in pairs.iter().enumerate() {
            let open = &tree.open;
            let first = index == 0;
            arms.push(format!(
                ".{variant} => ({first}, {open}<{item}>(mut {owner}.{field}))"
            ));
        }
        Ok(block(&[format!("match {selector} {{ {} }}", arms.join(", "))]))
    }

    // Borrow exactly the rows chosen by a proven mutable projection.
    // Evaluate its Copy selector once, before opening the Box and before
    // evaluating the remaining arguments. Repack the same branch on exit.
    pub(super) fn invoke_selected_branch(
        &mut self,
        projection: &'tcx Expr<'tcx>,
        base: &'tcx Expr<'tcx>,
        selector: &'tcx Expr<'tcx>,
        pairs: BranchChoice,
        binding: String,
        call: String,
    ) -> Code {
        let serial = base.hir_id.local_id.as_u32();
        let selected = self.unique_local(format!("baSide{serial}"));
        let node = self.unique_local(format!("baBoxNode{serial}"));
        let ty = self.check.expr_ty_adjusted(base).peel_refs();
        let item = self.tree_item(ty)?;
        let tree = self.program.types.binary_trees
            .get(&ty.ty_adt_def().ok_or("branch receiver")?.did())
            .ok_or("branch receiver")?;
        let [(_, left), (_, right)] = pairs;
        let left = ident(&left);
        let right = ident(&right);
        let sel = self.expr(selector)?;
        let previous = std::mem::replace(&mut self.suppress_box_copy, true);
        let mut setup = Vec::new();
        let owner = self.exclusive_place(base, &mut setup);
        self.suppress_box_copy = previous;
        let owner = owner?.ok_or("branch receiver place")?;
        if !setup.is_empty() {
            return Err("computed branch receiver".into());
        }
        let pack = &tree.pack;
        let id = self.check.type_dependent_def_id(projection.hir_id).ok_or("branch projection")?;
        let types = self.check.node_args(projection.hir_id);
        let key = self.call_key(id, types)?;
        let side = self.unique_local(format!("baSelector{serial}"));
        let outer = std::mem::replace(&mut self.loan_claimed, true);
        let loan = self.invoke_instantiated(
            key, &[base, selector], None, Some(types), Some(&[&node, &side]),
            Some((projection.hir_id, projection.span)),
        );
        let unclaimed = std::mem::replace(&mut self.loan_claimed, outer);
        let loan = loan?;
        if unclaimed {
            return Err("unproved branch projection".into());
        }
        Ok(block(&[
            format!("let {side} = {sel}"),
            format!("let {node}: {} = {owner}.take()", self.ty(ty)?),
            format!("let ({selected}, {binding}) = {loan}"),
            format!("defer {{ if {selected} {{ {node}.{left} = {pack}<{item}>(move {binding}) }} else {{ {node}.{right} = {pack}<{item}>(move {binding}) }}; {owner}.set(move {node}) }}"),
            call,
        ]))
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
    pub(super) fn real_option_method(&self, id: DefId, name: &str) -> bool {
        self.tcx.item_name(id).as_str() == name && self.program.types.is_option_method(id)
    }

    // Rust evaluates the receiver before the selector, but the conditional
    // emission matches on the selector first. The reordering is exact only
    // when the receiver is an inert place: a plain local or its builtin
    // dereferences, with no overloaded deref or call that could observe.
    fn inert_place(&self, expr: &Expr<'tcx>) -> bool {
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
    fn branch_receiver(&mut self, receiver: &'tcx Expr<'tcx>) -> Code {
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
}
