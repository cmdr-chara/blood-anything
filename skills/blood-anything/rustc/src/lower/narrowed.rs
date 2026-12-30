// "self.slice = &self.slice[..n]" keeps the lender in Rust, but in Blood the
// new view would borrow the place that it overwrites. Store the original view
// next to its current length instead, and cut the view at every read.
use super::*;
use crate::LangItem;
use hir::intravisit::{self, Visitor};
use rustc_span::Symbol;

struct Narrowing<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    found: Vec<(DefId, Symbol)>,
}

fn narrowed_parts<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, DefId, Symbol)> {
    let E::Assign(place, value, _) = expr.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, cut) = value.kind else {
        return None;
    };
    let E::Index(source, range, _) = cut.kind else {
        return None;
    };
    let (E::Field(owner, name), E::Field(from, other)) = (&place.kind, &source.kind) else {
        return None;
    };
    let (E::Path(hir::QPath::Resolved(_, left)), E::Path(hir::QPath::Resolved(_, right))) =
        (&owner.kind, &from.kind)
    else {
        return None;
    };
    let ty::Adt(def, _) = check.expr_ty(owner).peel_refs().kind() else {
        return None;
    };
    let range_to = check
        .expr_ty(range)
        .ty_adt_def()
        .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::RangeTo));
    (name.name == other.name
        && left.res == right.res
        && matches!(left.res, Res::Local(_))
        && range_to
        && def.is_struct()
        && def.did().is_local()
        && crate::types::shared_slice(check.expr_ty(place)))
    .then_some((owner, cut, def.did(), name.name))
}

impl<'tcx> Visitor<'tcx> for Narrowing<'tcx> {
    type NestedFilter = rustc_middle::hir::nested_filter::OnlyBodies;

    fn maybe_tcx(&mut self) -> TyCtxt<'tcx> {
        self.tcx
    }

    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let Some((_, _, owner, name)) = narrowed_parts(self.tcx, self.check, expr) {
            self.found.push((owner, name));
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> crate::types::Types<'tcx> {
    pub(crate) fn register_narrowed_slices(&mut self) {
        let tcx = self.tcx;
        for owner in tcx.hir_body_owners() {
            if !matches!(tcx.def_kind(owner), DefKind::Fn | DefKind::AssocFn) {
                continue;
            }
            let mut search = Narrowing {
                tcx,
                check: tcx.typeck(owner),
                found: Vec::new(),
            };
            search.visit_expr(tcx.hir_body_owned_by(owner).value);
            for (owner, name) in search.found {
                let private = tcx
                    .adt_def(owner)
                    .all_fields()
                    .any(|field| field.name == name && !field.vis.is_public());
                if private {
                    self.narrowed_slices.insert((owner, name));
                }
            }
        }
    }

    pub(crate) fn narrowed_slice(&self, owner: Ty<'tcx>, name: Symbol) -> bool {
        !self.narrowed_slices.is_empty()
            && owner
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.narrowed_slices.contains(&(def.did(), name)))
    }
}

// The stored names differ from the Rust field on purpose: a read that does
// not go through these functions names a missing field and is refused.
pub(crate) fn narrowed_names(name: Symbol) -> (String, String) {
    (format!("baFull_{name}"), format!("baLen_{name}"))
}

// Every use of a local slice that is only ever replaced by its own prefix.
struct Prefixes<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a TypeckResults<'tcx>,
    key: hir::HirId,
    cuts: usize,
    other: bool,
}

fn prefix_cut<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &'tcx Expr<'tcx>,
    key: hir::HirId,
) -> Option<&'tcx Expr<'tcx>> {
    let local = |expr: &Expr<'tcx>| {
        matches!(expr.kind, E::Path(ref path)
        if check.qpath_res(path, expr.hir_id) == Res::Local(key))
    };
    let E::Assign(place, value, _) = expr.kind else {
        return None;
    };
    let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, cut) = value.kind else {
        return None;
    };
    let E::Index(source, range, _) = cut.kind else {
        return None;
    };
    (local(place)
        && local(source)
        && check
            .expr_ty(range)
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::RangeTo)))
    .then_some(cut)
}

impl<'tcx> Visitor<'tcx> for Prefixes<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let E::Closure(closure) = expr.kind {
            self.other |= self
                .tcx
                .upvars_mentioned(closure.def_id)
                .is_some_and(|upvars| upvars.contains_key(&self.key));
        }
        if let Some(cut) = prefix_cut(self.tcx, self.check, expr, self.key) {
            self.cuts += 1;
            let E::Index(_, range, _) = cut.kind else {
                return;
            };
            self.visit_expr(range);
            return;
        }
        let target = match expr.kind {
            E::Assign(place, ..) | E::AssignOp(_, place, _) | E::AddrOf(_, _, place) => Some(place),
            _ => None,
        };
        self.other |= target.is_some_and(|place| {
            matches!(place.kind, E::Path(ref path)
            if self.check.qpath_res(path, place.hir_id) == Res::Local(self.key))
        });
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // `let mut heap = &mut owner[..]` followed by `heap = &mut heap[..n]`:
    // the borrow keeps the owner untouched, so its prefix is always the slice.
    pub(super) fn prefix_binding(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, whole) = init.kind else {
            return Ok(false);
        };
        let E::Index(source, range, _) = whole.kind else {
            return Ok(false);
        };
        let source_ty = self.check.expr_ty(source).peel_refs();
        if self.expr_local(source).is_none()
            || !(source_ty.is_slice() || self.program.types.vec_element(source_ty).is_some())
            || !self
                .check
                .expr_ty(range)
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::RangeFull))
        {
            return Ok(false);
        }
        let mut uses = Prefixes {
            tcx: self.tcx,
            check: self.check.raw,
            key,
            cuts: 0,
            other: false,
        };
        uses.visit_block(block);
        if uses.cuts == 0 || uses.other {
            return Ok(false);
        }
        let Some(owner) = self.exclusive_place(source, lines)? else {
            return Ok(false);
        };
        let len = self.unique_local(format!("baLen{}", key.local_id.as_u32()));
        lines.push(format!("let {len}: u64 = {owner}.len()"));
        self.bindings.insert(key, format!("{owner}[..{len}]"));
        self.prefix_locals.insert(key, (owner, len));
        Ok(true)
    }

    // Swapping needs a place, and the prefix starts where its owner does.
    pub(super) fn prefix_swap(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        first: &'tcx Expr<'tcx>,
        second: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let (owner, len) = self.prefix_locals.get(&self.expr_local(receiver)?)?.clone();
        let n = receiver.hir_id.local_id.as_u32();
        let (left, right) = (
            self.unique_local(format!("baSwap{n}_0")),
            self.unique_local(format!("baSwap{n}_1")),
        );
        Some(self.expr(first).and_then(|first| {
            let second = self.expr(second)?;
            Ok(block(&[
                format!("let {left}: u64 = {first}"),
                format!("let {right}: u64 = {second}"),
                format!("assert ({left} < {len} && {right} < {len})"),
                format!("{owner}.swap({left}, {right})"),
                "()".into(),
            ]))
        }))
    }

    pub(super) fn prefix_assignment(&mut self, expr: &'tcx Expr<'tcx>) -> Option<Code> {
        let E::Assign(place, ..) = expr.kind else {
            return None;
        };
        let key = self.expr_local(place)?;
        let len = self.prefix_locals.get(&key)?.1.clone();
        let cut = prefix_cut(self.tcx, self.check.raw, expr, key)?;
        let size = self.unique_local(format!("baNarrow{}", expr.hir_id.local_id.as_u32()));
        Some(self.expr(cut).map(|value| {
            block(&[
                format!("let {size}: u64 = ({value}).len()"),
                format!("{len} = {size}"),
            ])
        }))
    }

    pub(super) fn narrowed_read(&mut self, owner: &'tcx Expr<'tcx>, name: Symbol) -> Option<Code> {
        if !self
            .program
            .types
            .narrowed_slice(self.check.expr_ty_adjusted(owner), name)
        {
            return None;
        }
        let mut root = owner;
        while let E::Field(base, _) = root.kind {
            root = base;
        }
        if !matches!(root.kind, E::Path(_)) {
            return Some(Err("narrowed slice of a computed owner".into()));
        }
        let (full, len) = narrowed_names(name);
        Some(
            self.expr(owner)
                .map(|base| format!("{base}.{full}[..{base}.{len}]")),
        )
    }

    pub(super) fn narrowed_assignment(&mut self, expr: &'tcx Expr<'tcx>) -> Option<Code> {
        let (E::Assign(place, ..) | E::AssignOp(_, place, _)) = expr.kind else {
            return None;
        };
        let E::Field(owner, name) = place.kind else {
            return None;
        };
        if !self
            .program
            .types
            .narrowed_slice(self.check.expr_ty_adjusted(owner), name.name)
        {
            return None;
        }
        let Some((_, cut, ..)) = narrowed_parts(self.tcx, self.check.raw, expr) else {
            return Some(Err("replaced narrowed slice".into()));
        };
        let (_, len) = narrowed_names(name.name);
        let size = self.unique_local(format!("baNarrow{}", expr.hir_id.local_id.as_u32()));
        Some(self.expr(cut).and_then(|value| {
            let base = self.expr(owner)?;
            Ok(block(&[
                format!("let {size}: u64 = {value}.len()"),
                format!("{base}.{len} = {size}"),
            ]))
        }))
    }

    pub(super) fn narrowed_field(
        &mut self,
        ty: Ty<'tcx>,
        field: &'tcx hir::ExprField<'tcx>,
    ) -> Option<Code> {
        if !self.program.types.narrowed_slice(ty, field.ident.name) {
            return None;
        }
        if !matches!(field.expr.kind, E::Path(_)) {
            return Some(Err("computed narrowed slice".into()));
        }
        let (full, len) = narrowed_names(field.ident.name);
        Some(
            self.expr(field.expr)
                .map(|value| format!("{full}: {value}, {len}: {value}.len()")),
        )
    }

    fn contains_narrowed(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        def.is_struct()
            && def.did().is_local()
            && def.all_fields().any(|field| {
                self.program
                    .types
                    .narrowed_slices
                    .contains(&(def.did(), field.name))
                    || self.contains_narrowed(
                        self.tcx
                            .type_of(field.did)
                            .instantiate(self.tcx, args)
                            .skip_normalization(),
                    )
            })
    }

    // A witness may write through any view held by its receiver as far as
    // Blood can tell. Give the callee a view of a private copy: Rust only
    // has shared access to these elements, so both hold the same values.
    pub(super) fn writable_reader(
        &mut self,
        ty: Ty<'tcx>,
        value: &str,
        setup: &mut Vec<String>,
    ) -> Option<Code> {
        if !self.contains_narrowed(ty) {
            return None;
        }
        let Some(value) = value.strip_prefix("move ") else {
            return Some(Err("borrowed generic reader".into()));
        };
        let source = self.unique_local(format!("baReader{}", setup.len()));
        Some(self.ty(ty).and_then(|name| {
            setup.push(format!("let {source}: {name} = {value}"));
            Ok(format!("move {}", self.rebuilt_reader(ty, &source, setup)?))
        }))
    }

    fn rebuilt_reader(&mut self, ty: Ty<'tcx>, path: &str, setup: &mut Vec<String>) -> Code {
        let ty::Adt(def, args) = ty.kind() else {
            return Err("generic reader field".into());
        };
        if def.has_dtor(self.tcx) {
            return Err("generic reader destructor".into());
        }
        let mut entries = Vec::new();
        for field in def.all_fields() {
            let inner = self
                .tcx
                .type_of(field.did)
                .instantiate(self.tcx, args)
                .skip_normalization();
            if self
                .program
                .types
                .narrowed_slices
                .contains(&(def.did(), field.name))
            {
                let ty::Ref(_, slice, _) = inner.kind() else {
                    return Err("generic reader field".into());
                };
                let ty::Slice(element) = slice.kind() else {
                    return Err("generic reader field".into());
                };
                if !element.is_primitive() || wide_int(*element) {
                    return Err("generic reader element".into());
                }
                let element = self.ty(*element)?;
                let (full, len) = narrowed_names(field.name);
                let rows = self.unique_local(format!("baReaderRows{}", setup.len()));
                setup.push(format!(
                    "let {rows}: Vec<{element}> = {path}.{full}.to_vec()"
                ));
                self.program.types.witness_declarations.borrow_mut().insert(
                    "baWritable".into(),
                    "fn baWritable<T>(mut source: [T]) -> [T] from { source } {\n    source\n}"
                        .into(),
                );
                entries.push(format!(
                    "{full}: baWritable<{element}>(mut {rows}), {len}: {path}.{len}"
                ));
            } else {
                let name = ident(field.name);
                let value = if self.contains_narrowed(inner) {
                    self.rebuilt_reader(inner, &format!("{path}.{name}"), setup)?
                } else if inner.is_primitive() && !wide_int(inner) {
                    format!("{path}.{name}")
                } else {
                    return Err("generic reader field".into());
                };
                entries.push(format!("{name}: {value}"));
            }
        }
        Ok(format!("{} {{ {} }}", self.ty(ty)?, entries.join(", ")))
    }
}
