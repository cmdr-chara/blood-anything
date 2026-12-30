//! Shared forward links stored as vectors of nullable node indices.
//! Iteration observes the first link only. The input supplies all levels.
use super::*;
use crate::program::{loan_option_none, strip_trivial_hir as strip};
use crate::types::owned_chain::last;

mod search;
pub(in crate::lower) use search::LevelSearch;

pub(super) struct LevelRows<'tcx> {
    pub(in crate::lower) payloads: [Ty<'tcx>; 2],
    pointer: Ty<'tcx>,
    node: String,
    root: String,
    links: String,
}

impl<'tcx> LevelRows<'tcx> {
    fn input(
        types: &Types<'tcx>,
        collection: Ty<'tcx>,
        expected: Option<Ty<'tcx>>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let ty::Adt(container, fields) = *collection.kind() else {
            return None;
        };
        if !container.did().is_local() || !container.is_struct() || container.repr().packed() {
            return None;
        }
        let mut roots = container.all_fields().filter(|f| {
            let ty = f.ty(tcx, fields).skip_normalization();
            ty.is_raw_ptr() && expected.is_none_or(|pointer| pointer == ty)
        });
        let root = roots.next()?;
        let pointer = root.ty(tcx, fields).skip_normalization();
        if roots.next().is_some() || !types.recursive_link(pointer) {
            return None;
        }
        let ty::RawPtr(node, _) = *pointer.kind() else {
            return None;
        };
        let ty::Adt(record, vars) = *node.kind() else {
            return None;
        };
        if record.repr().packed() || record.has_dtor(tcx) || vars.len() != 2 {
            return None;
        }
        let mut args = vars.types();
        let payloads = [args.next()?, args.next()?];
        if !payloads.iter().all(|t| {
            matches!(t.kind(), ty::Param(_) | ty::Int(_) | ty::Uint(_) | ty::Char) && !wide_int(*t)
        }) {
            return None;
        }
        let [key, value, forward] = record.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let vector = forward.ty(tcx, vars).skip_normalization();
        let ty::Adt(_, allocator) = *vector.kind() else {
            return None;
        };
        if types.vec_element(vector)? != pointer
            || !types.global_allocator(allocator)
            || types.option_payload(key.ty(tcx, vars).skip_normalization())? != payloads[0]
            || types.option_payload(value.ty(tcx, vars).skip_normalization())? != payloads[1]
        {
            return None;
        }
        Some(Self {
            pointer,
            payloads,
            node: types.blood(node).ok()?,
            root: ident(root.name),
            links: ident(forward.name),
        })
    }
}

pub(crate) struct Levels<'tcx> {
    pub(super) layout: String,
    pub(super) output: String,
    pub(super) rows: LevelRows<'tcx>,
    pub(super) header: Option<String>,
    current: String,
}

impl<'tcx> Levels<'tcx> {
    pub(super) fn input(types: &Types<'tcx>, sig: ty::FnSig<'tcx>) -> Option<Self> {
        let [input] = sig.inputs() else { return None };
        let ty::Ref(_, owner, mode) = *input.kind() else {
            return None;
        };
        let iter = if mode.is_mut() { owner } else { sig.output() };
        let ty::Adt(def, args) = *iter.kind() else {
            return None;
        };
        let tcx = types.tcx;
        if !def.did().is_local() || !def.is_struct() || def.repr().packed() || def.has_dtor(tcx) {
            return None;
        }
        let [current, marker] = def.non_enum_variant().fields.raw.as_slice() else {
            return None;
        };
        let pointer = current.ty(tcx, args).skip_normalization();
        let phantom = marker.ty(tcx, args).skip_normalization();
        let ty::Adt(tag, params) = *phantom.kind() else {
            return None;
        };
        if !tag.is_phantom_data() {
            return None;
        }
        let ty::Ref(_, collection, hir::Mutability::Not) = *params.type_at(0).kind() else {
            return None;
        };
        let rows = LevelRows::input(types, collection, Some(pointer))?;
        let payloads = rows.payloads;
        let layout = format!("(u64, Vec<{}>)", rows.node);
        let (header, output) = if mode.is_mut() {
            let ty::Tuple(pair) = *types.option_payload(sig.output())?.kind() else {
                return None;
            };
            let matches_fields = pair.iter().zip(payloads).all(|(item, payload)| {
                matches!(*item.kind(), ty::Ref(_, ty, hir::Mutability::Not) if ty == payload)
            });
            if pair.len() != 2 || !matches_fields {
                return None;
            }
            (
                None,
                format!(
                    "Option<({}, {})>",
                    types.blood(payloads[0]).ok()?,
                    types.blood(payloads[1]).ok()?
                ),
            )
        } else {
            if collection != owner {
                return None;
            }
            (Some(rows.root.clone()), layout.clone())
        };
        Some(Self {
            layout,
            output,
            rows,
            header,
            current: ident(current.name),
        })
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    fn validate_levels(&mut self, name: &str, links_field: &str) -> Vec<String> {
        let row = self.unique_local("baRow".into());
        let level = self.unique_local("baLevel".into());
        let nodes = format!("{name}.1");
        let links = format!("{nodes}[{row}].{}", links_field);
        vec![
            format!("assert {name}.0 > 0u64 && {name}.0 <= {nodes}.len()"),
            format!(
                "for {row} in 0u64..{nodes}.len() {{ for {level} in 0u64..{links}.len() {{ assert {links}[{level}] <= {nodes}.len() }} }}"
            ),
        ]
    }

    pub(super) fn levels_body(
        &mut self,
        body: &'tcx hir::Body<'tcx>,
        owner: hir::HirId,
        name: &str,
        view: &Levels<'tcx>,
    ) -> Option<String> {
        let tail = direct_tail(body.value)?;
        let nodes = format!("{name}.1");
        let mut lines = self.validate_levels(name, &view.rows.links);
        if let Some(root) = &view.header {
            let E::Struct(_, [first, marker], hir::StructTailExpr::None) = tail.kind else {
                return None;
            };
            let E::Field(base, field) = first.expr.kind else {
                return None;
            };
            let E::Path(ref path) = marker.expr.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), ctor) = self.check.qpath_res(path, marker.expr.hir_id)
            else {
                return None;
            };
            if !self
                .tcx
                .is_lang_item(self.tcx.parent(ctor), crate::LangItem::PhantomData)
                || self.expr_local(base)? != owner
                || ident(field.name) != *root
                || ident(first.ident.name) != view.current
                || !builtin_reborrow(self.check.expr_adjustments(base))
            {
                return None;
            }
            lines.push(format!("({name}.0, {nodes}.clone())"));
        } else {
            let (left, right) = self.level_step(tail, owner, view)?;
            let forward = format!("{nodes}[{name}.0 - 1u64].{}", view.rows.links);
            let next = self.unique_local("baNext".into());
            let key = self.unique_local("baKey".into());
            let value = self.unique_local("baValue".into());
            let output = &view.output;
            let payload = format!("{nodes}[{next} - 1u64]");
            let found = block(&[format!("return {output}.Some(({key}, {value}))")]);
            let second = block(&[format!("if {payload}.{right} is .Some({value}) {found}")]);
            // Missing first link and null both leave the cursor in place.
            // Missing payloads still advance the cursor before yielding None.
            lines.extend([
                format!("if {forward}.len() == 0u64 {{ return {output}.None }}"),
                format!("let {next} = {forward}[0]"),
                format!("if {next} == 0u64 {{ return {output}.None }}"),
                format!("{name}.0 = {next}"),
                format!("if {payload}.{left} is .Some({key}) {second}"),
                format!("{output}.None"),
            ]);
        }
        Some(block(&lines))
    }

    fn level_step(
        &self,
        tail: &'tcx Expr<'tcx>,
        owner: hir::HirId,
        view: &Levels<'tcx>,
    ) -> Option<(String, String)> {
        let E::Block(scan, None) = tail.kind else {
            return None;
        };
        let ([read, check, unwrap, test, write], result) = last(scan)? else {
            return None;
        };
        let (slot, first) = local(read)?;
        let E::MethodCall(_, vector, [], _) = first.kind else {
            return None;
        };
        let E::Field(reference, field) = vector.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, node) = reference.kind else {
            return None;
        };
        let E::Unary(UnOp::Deref, current) = node.kind else {
            return None;
        };
        if !self.inherent_slice_method(self.check.type_dependent_def_id(first.hir_id)?, &["first"])
            || ident(field.name) != view.rows.links
            || !self.level_place(current, owner, view)
        {
            return None;
        }
        let E::Match(branch, _, MatchSource::TryDesugar(_)) = statement(check)?.kind else {
            return None;
        };
        let E::Call(try_fn, [arg]) = branch.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(try_fn).kind() else {
            return None;
        };
        if !self.tcx.is_lang_item(id, crate::LangItem::TryTraitBranch)
            || self.expr_local(arg)? != slot
        {
            return None;
        }
        let (next, load) = local(unwrap)?;
        let E::Unary(UnOp::Deref, call) = load.kind else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = call.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(call.hir_id)?;
        if !self.program.types.is_option_method(id)
            || self.tcx.item_name(id).as_str() != "unwrap"
            || self.expr_local(base)? != slot
        {
            return None;
        }
        let E::If(cond, yes, None) = statement(test)?.kind else {
            return None;
        };
        self.raw_null_test(strip(cond), next, view.rows.pointer)?;
        let E::Block(exit, None) = yes.kind else {
            return None;
        };
        let ([], ret) = last(exit)? else { return None };
        let E::Ret(Some(none)) = ret.kind else {
            return None;
        };
        let E::Assign(place, value, _) = statement(write)?.kind else {
            return None;
        };
        if !loan_option_none(self.tcx, self.check.raw, none)
            || !self.level_place(place, owner, view)
            || self.expr_local(value)? != next
        {
            return None;
        }
        let E::Ret(Some(pair)) = result.kind else {
            return None;
        };
        self.level_pair(pair, next, view)
    }

    fn level_place(&self, place: &Expr<'tcx>, owner: hir::HirId, view: &Levels<'tcx>) -> bool {
        matches!(place.kind,E::Field(base,field) if self.expr_local(base)==Some(owner)
            && builtin_reborrow(self.check.expr_adjustments(base)) && ident(field.name)==view.current)
    }

    fn level_pair(
        &self,
        pair: &'tcx Expr<'tcx>,
        next: hir::HirId,
        view: &Levels<'tcx>,
    ) -> Option<(String, String)> {
        let E::Match(subject, [hit, miss], MatchSource::Normal) = pair.kind else {
            return None;
        };
        let E::Tup([first, second]) = subject.kind else {
            return None;
        };
        let PatKind::Tuple([left, right], dots) = hit.pat.kind else {
            return None;
        };
        let E::Call(ctor, [parts]) = hit.body.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(ctor).kind() else {
            return None;
        };
        let E::Tup([key, value]) = parts.kind else {
            return None;
        };
        if hit.guard.is_some()
            || miss.guard.is_some()
            || dots.as_opt_usize().is_some()
            || !matches!(miss.pat.kind, PatKind::Wild)
            || !loan_option_none(self.tcx, self.check.raw, miss.body)
            || !matches!(ctor.kind, E::Path(_))
            || !matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
            || !self
                .tcx
                .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionSome)
            || self.expr_local(key)? != self.some_binding(left)?
            || self.expr_local(value)? != self.some_binding(right)?
        {
            return None;
        }
        Some((
            self.level_payload(first, next, view.rows.payloads[0])?,
            self.level_payload(second, next, view.rows.payloads[1])?,
        ))
    }

    fn level_payload(
        &self,
        call: &'tcx Expr<'tcx>,
        next: hir::HirId,
        payload: Ty<'tcx>,
    ) -> Option<String> {
        let E::MethodCall(_, base, [], _) = call.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(call.hir_id)?;
        let ty = self.check.expr_ty(base);
        if !self.program.types.is_option_method(method)
            || self.tcx.item_name(method).as_str() != "as_ref"
            || self.program.types.option_payload(ty)? != payload
        {
            return None;
        }
        self.tree_field(base, next, ty)
    }
}
