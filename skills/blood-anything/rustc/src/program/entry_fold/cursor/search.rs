//! Follow exclusive field loans through a short-circuiting iterator search.
//! The predicate must insert the projected key exactly once, returning
//! true precisely when the insertion created an entry.
use super::*;

pub(super) struct Search<'tcx> {
    pub(super) items: Path,
    pub(super) test: &'tcx Expr<'tcx>,
    pub(super) item: hir::HirId,
    pub(super) mapped: bool,
    pub(super) reverse: bool,
}

impl<'tcx> Flow<'tcx> {
    pub(super) fn loan(&self, expr: &Expr<'tcx>) -> Option<Path> {
        if !builtin_reborrow(self.check.expr_adjustments(expr)) {
            return None;
        }
        match expr.kind {
            E::Path(_) => self
                .locals
                .get(&local_path_binding(self.check, expr)?)
                .cloned(),
            E::Field(base, field) => {
                let mut path = self.loan(base)?;
                path.push(field.name);
                Some(path)
            }
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) => self.loan(place),
            _ => None,
        }
    }

    fn bind(&mut self, pat: &hir::Pat<'tcx>, path: Path) -> Option<()> {
        match pat.kind {
            PatKind::Struct(_, fields, _) => {
                for field in fields {
                    let mut child = path.clone();
                    child.push(field.ident.name);
                    self.bind(field.pat, child)?;
                }
            }
            PatKind::Binding(_, id, _, None)
                if matches!(
                    self.check.node_type(id).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                ) =>
            {
                self.locals.insert(id, path);
            }
            PatKind::Wild => (),
            _ => return None,
        }
        Some(())
    }

    pub(super) fn method(&self, expr: &Expr<'tcx>) -> Option<DefId> {
        self.check.type_dependent_def_id(expr.hir_id)
    }

    pub(super) fn map_call(&self, expr: &Expr<'tcx>, name: &str) -> Option<Path> {
        let E::MethodCall(_, table, _, _) = expr.kind else {
            return None;
        };
        let id = self.method(expr)?;
        let owner = self
            .tcx
            .type_of(self.tcx.impl_of_assoc(id)?)
            .skip_binder()
            .ty_adt_def()?;
        if !self.tcx.is_diagnostic_item(sym::HashMap, owner.did())
            || self.tcx.trait_of_assoc(id).is_some()
            || self.tcx.item_name(id).as_str() != name
        {
            return None;
        }
        self.loan(table)
    }

    pub(super) fn search(
        &mut self,
        types: &Types<'tcx>,
        block: &'tcx hir::Block<'tcx>,
    ) -> Option<Access> {
        let Search {
            items,
            test,
            item,
            mapped,
            reverse,
        } = self.search_parts(block)?;
        let (entries, project) = if mapped {
            (self.vacancy(test, item)?, None)
        } else {
            let (entries, callback) = self.fresh(types, test, item)?;
            (entries, Some(callback))
        };
        Some(Access {
            entries,
            items,
            project,
            operation: Operation::Find { reverse },
        })
    }

    pub(super) fn search_parts(&mut self, block: &'tcx hir::Block<'tcx>) -> Option<Search<'tcx>> {
        for stmt in block.stmts {
            let hir::StmtKind::Let(binding) = stmt.kind else {
                return None;
            };
            if binding.els.is_some() {
                return None;
            }
            self.bind(binding.pat, self.loan(binding.init?)?)?;
        }
        let tail = strip_trivial_hir(block.expr?);
        let E::MethodCall(_, source, [predicate], _) = tail.kind else {
            return None;
        };
        let method = self.method(tail)?;
        let owner = self.tcx.trait_of_assoc(method)?;
        let is_iterator = self.tcx.is_lang_item(owner, crate::LangItem::Iterator);
        let E::Closure(closure) = predicate.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [item] = body.params else { return None };
        let item = by_value(item.pat)?;
        let test = strip_trivial_hir(body.value);
        let mapped = is_iterator && self.tcx.item_name(method).as_str() == "find_map";
        let (source, reverse) = if mapped {
            if let E::MethodCall(_, cursor, [], _) = source.kind {
                let reverse = self.method(source)?;
                if self.tcx.trait_of_assoc(reverse)? != owner
                    || self.tcx.item_name(reverse).as_str() != "rev"
                    || !builtin_reborrow(self.check.expr_adjustments(source))
                {
                    return None;
                }
                (cursor, true)
            } else {
                (source, false)
            }
        } else {
            let reverse = match self.tcx.item_name(method).as_str() {
                "find" if is_iterator => false,
                "rfind"
                    if owner.krate == self.tcx.lang_items().iterator_trait()?.krate
                        && self.tcx.item_name(owner).as_str() == "DoubleEndedIterator" =>
                {
                    true
                }
                _ => return None,
            };
            (source, reverse)
        };
        let items = self.loan(source)?;
        Some(Search {
            items,
            test,
            item,
            mapped,
            reverse,
        })
    }

    fn fresh(
        &self,
        types: &Types<'tcx>,
        test: &Expr<'tcx>,
        item: hir::HirId,
    ) -> Option<(Path, Path)> {
        let E::MethodCall(_, insertion, [], _) = test.kind else {
            return None;
        };
        let option = self.method(test)?;
        if !types.is_option_method(option)
            || self.tcx.item_name(option).as_str() != "is_none"
            || !builtin_reborrow(self.check.expr_adjustments(insertion))
        {
            return None;
        }
        let E::MethodCall(_, _, [key, unit], _) = insertion.kind else {
            return None;
        };
        if !matches!(unit.kind, E::Tup([])) {
            return None;
        }
        let entries = self.map_call(insertion, "insert")?;
        let E::Call(callback, [arg]) = key.kind else {
            return None;
        };
        if !self.tcx.is_lang_item(
            self.tcx.trait_of_assoc(self.method(key)?)?,
            crate::LangItem::FnMut,
        ) || local_path_binding(self.check, arg)? != item
            || !builtin_reborrow(self.check.expr_adjustments(arg))
            || !self.check.expr_adjustments(key).is_empty()
        {
            return None;
        }
        Some((entries, self.loan(callback)?))
    }

    pub(super) fn option_ctor(&self, expr: &Expr<'tcx>, lang: crate::LangItem) -> Option<()> {
        let E::Path(ref path) = expr.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), id) = self.check.qpath_res(path, expr.hir_id) else {
            return None;
        };
        self.tcx
            .is_lang_item(self.tcx.parent(id), lang)
            .then_some(())
    }

    // Split the two exits, whether vacancy yields a value directly
    // or exits the closure early. Occupancy must have no effects.
    fn vacancy(&self, expr: &'tcx Expr<'tcx>, item: hir::HirId) -> Option<Path> {
        let (branch, fallback) = match expr.kind {
            E::Block(block, None) if block.stmts.len() == 1 => {
                let (hir::StmtKind::Expr(branch) | hir::StmtKind::Semi(branch)) =
                    block.stmts[0].kind
                else {
                    return None;
                };
                (branch, Some(block.expr?))
            }
            _ => (expr, None),
        };
        let E::If(cond, yes, no) = branch.kind else {
            return None;
        };
        let none = match (no, fallback) {
            (Some(no), None) | (None, Some(no)) => no,
            _ => return None,
        };
        self.option_ctor(strip_trivial_hir(none), crate::LangItem::OptionNone)?;
        let E::Let(test) = strip_trivial_hir(cond).kind else {
            return None;
        };
        let PatKind::TupleStruct(ref path, [slot], _) = test.pat.kind else {
            return None;
        };
        let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, test.pat.hir_id) else {
            return None;
        };
        let variant = self.tcx.parent(ctor);
        let lookup = test.init;
        let E::MethodCall(_, _, [key], _) = lookup.kind else {
            return None;
        };
        let entries = self.map_call(lookup, "entry")?;
        if self.tcx.item_name(variant).as_str() != "Vacant"
            || self.tcx.parent(variant) != self.check.expr_ty(lookup).ty_adt_def()?.did()
            || local_path_binding(self.check, key)? != item
            || !self.check.expr_adjustments(key).is_empty()
        {
            return None;
        }
        self.publish(yes, by_value(slot)?, fallback.is_some())?;
        Some(entries)
    }

    // Track the value copied from the vacant slot. Only intrinsic
    // primitive Clone qualifies under the receiver's BaEntryKey domain.
    fn publish(&self, expr: &Expr<'tcx>, slot: hir::HirId, early: bool) -> Option<()> {
        let E::Block(block, None) = expr.kind else {
            return None;
        };
        let mut copies = HashSet::new();
        let mut inserted = false;
        let mut result = block.expr;
        for (index, stmt) in block.stmts.iter().enumerate() {
            match stmt.kind {
                hir::StmtKind::Let(binding) if binding.els.is_none() && !inserted => {
                    let init = binding.init?;
                    let E::MethodCall(_, key, [], _) = init.kind else {
                        return None;
                    };
                    if self.method(init)? != self.tcx.lang_items().clone_fn()?
                        || !builtin_reborrow(self.check.expr_adjustments(key))
                        || !self.check.expr_adjustments(init).is_empty()
                    {
                        return None;
                    }
                    self.slot_method(key, slot, "key")?;
                    copies.insert(by_value(binding.pat)?);
                }
                hir::StmtKind::Semi(call) if !inserted => {
                    self.slot_method(call, slot, "insert")?;
                    let E::MethodCall(_, _, [unit], _) = call.kind else {
                        return None;
                    };
                    if !matches!(unit.kind, E::Tup([])) {
                        return None;
                    }
                    inserted = true;
                }
                hir::StmtKind::Semi(ret) if result.is_none() && index + 1 == block.stmts.len() => {
                    result = Some(ret)
                }
                _ => return None,
            }
        }
        let value = match result?.kind {
            E::Ret(Some(value)) => value,
            _ if !early => result?,
            _ => return None,
        };
        let E::Call(ctor, [payload]) = value.kind else {
            return None;
        };
        self.option_ctor(ctor, crate::LangItem::OptionSome)?;
        (inserted && copies.contains(&local_path_binding(self.check, payload)?)).then_some(())
    }

    fn slot_method(&self, call: &Expr<'tcx>, slot: hir::HirId, name: &str) -> Option<()> {
        let E::MethodCall(_, receiver, _, _) = call.kind else {
            return None;
        };
        let id = self.method(call)?;
        (self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.item_name(id).as_str() == name
            && id.krate == self.tcx.get_diagnostic_item(sym::HashMap)?.krate
            && local_path_binding(self.check, receiver)? == slot
            && builtin_reborrow(self.check.expr_adjustments(receiver)))
        .then_some(())
    }
}
