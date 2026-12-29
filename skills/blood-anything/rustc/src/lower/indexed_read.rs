//! Read a scalar or owned text through a shared, opaque input.
//! For a scalar read from an owned enum the host performs the
//! resolved indexed method and the immediate borrowed conversion together.
//! It owns the temporary through the conversion (including unwind), and
//! returns None on panic. Only inert scalar operations can follow the read
//! before the Rust temporary's drop point.
mod keyed;
mod text;
use super::*;
use crate::program::{builtin_reborrow, direct_tail};
use crate::types::Types;
use hir::HirId;
use hir::intravisit::Visitor;

pub(crate) struct IndexedRead<'tcx> {
    owner: DefId,
    pub(super) operation: Option<Operation<'tcx>>,
    pub(super) keyed: Option<keyed::KeyedRead<'tcx>>,
    pub(super) text: HashMap<HirId, text::TextRead<'tcx>>,
    forwarded: HashSet<(DefId, HirId)>,
}

pub(super) struct Operation<'tcx> {
    pub(super) site: HirId,
    getter: DefId,
    convert: DefId,
    index: &'tcx Expr<'tcx>,
}

struct Proof<'a, 'tcx> {
    types: &'a Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    binding: HirId,
    chain: &'a mut HashSet<hir::BodyId>,
    read: IndexedRead<'tcx>,
    invalid: bool,
}

fn scalar(ty: Ty<'_>) -> bool {
    ty.is_bool() || (ty.is_numeric() && !wide_int(ty))
}

fn direct_function<'tcx>(check: &TypeckResults<'tcx>, fun: &'tcx Expr<'tcx>) -> Option<DefId> {
    let E::Path(ref path) = fun.kind else {
        return None;
    };
    let Res::Def(DefKind::Fn | DefKind::AssocFn, id) = check.qpath_res(path, fun.hir_id) else {
        return None;
    };
    Some(id)
}

impl<'tcx> Proof<'_, 'tcx> {
    fn inert(&self, expr: &'tcx Expr<'tcx>) -> bool {
        if !self.check.expr_adjustments(expr).is_empty() || !scalar(self.check.expr_ty(expr)) {
            return false;
        }
        match expr.kind {
            E::Path(ref path) => matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)),
            E::Lit(_) => true,
            E::Cast(inner, _) => self.inert(inner),
            _ => false,
        }
    }

    fn inert_tail(&self, conversion: &'tcx Expr<'tcx>) -> Option<()> {
        let tail = direct_tail(self.body.value)?;
        if tail.hir_id == conversion.hir_id {
            return Some(());
        }
        match tail.kind {
            E::MethodCall(_, value, [fallback], _) if value.hir_id == conversion.hir_id => {
                let method = self.check.type_dependent_def_id(tail.hir_id)?;
                (self.types.is_option_method(method)
                    && self.types.tcx.item_name(method).as_str() == "unwrap_or"
                    && self.inert(fallback))
                .then_some(())
            }
            E::Match(value, arms, MatchSource::Normal) if value.hir_id == conversion.hir_id => arms
                .iter()
                .all(|arm| arm.guard.is_none() && self.inert(arm.body))
                .then_some(()),
            _ => None,
        }
    }

    fn operation(
        &self,
        call: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
    ) -> Option<Operation<'tcx>> {
        let tcx = self.types.tcx;
        let check = self.check;
        let getter = check.type_dependent_def_id(call.hir_id)?;
        let item = check.expr_ty(call);
        let ty::Adt(def, args) = *item.kind() else {
            return None;
        };
        if !def.is_enum()
            || !args.is_empty()
            || !(self.types.enum_views.contains_key(&def.did())
                || self.types.imported_crates.contains(&def.did().krate))
            || self.types.blood(item).is_ok()
            || !check.expr_adjustments(call).is_empty()
            || !self.inert(index)
            || check.expr_ty(index) != tcx.types.usize
        {
            return None;
        }
        let hir::Node::Expr(borrow) = tcx.parent_hir_node(call.hir_id) else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, _) = borrow.kind else {
            return None;
        };
        let hir::Node::Expr(conversion) = tcx.parent_hir_node(borrow.hir_id) else {
            return None;
        };
        let E::Call(fun, [arg]) = conversion.kind else {
            return None;
        };
        if arg.hir_id != borrow.hir_id || !builtin_reborrow(check.expr_adjustments(arg)) {
            return None;
        }
        let convert = direct_function(check, fun)?;
        // An associated conversion can depend on generic arguments of its
        // enclosing impl even when its own signature is monomorphic.
        if tcx.def_kind(convert) != DefKind::Fn {
            return None;
        }
        for id in [getter, convert] {
            if tcx.trait_of_assoc(id).is_some()
                || track_caller(tcx, id)
                || !tcx.visibility(id).is_public()
                || tcx
                    .generics_of(id)
                    .own_params
                    .iter()
                    .any(|p| !matches!(p.kind, ty::GenericParamDefKind::Lifetime))
            {
                return None;
            }
        }
        let reader = normalized_signature(tcx, Key::original(getter)).ok()?;
        let converter = normalized_signature(tcx, Key::original(convert)).ok()?;
        let [receiver, position] = reader.inputs() else {
            return None;
        };
        let ty::Ref(_, target, hir::Mutability::Not) = *receiver.kind() else {
            return None;
        };
        if reader.safety().is_unsafe()
            || converter.safety().is_unsafe()
            || target.ty_adt_def()?.did() != self.read.owner
            || *position != tcx.types.usize
            || reader.output() != item
            || !matches!(converter.inputs(), [param] if matches!(*param.kind(), ty::Ref(_, t, hir::Mutability::Not) if t == item))
            || converter.output() != check.expr_ty(conversion)
            || !scalar(self.types.option_payload(converter.output())?)
        {
            return None;
        }
        self.inert_tail(conversion)?;
        Some(Operation {
            site: conversion.hir_id,
            getter,
            convert,
            index,
        })
    }

    fn use_of(&mut self, expr: &'tcx Expr<'tcx>) -> Option<()> {
        let tcx = self.types.tcx;
        if !builtin_reborrow(self.check.expr_adjustments(expr)) {
            return None;
        }
        let hir::Node::Expr(parent) = tcx.parent_hir_node(expr.hir_id) else {
            return None;
        };
        match parent.kind {
            E::MethodCall(_, receiver, [index], _) if receiver.hir_id == expr.hir_id => {
                if let Some(keyed) = self.keyed_read(parent, index) {
                    self.read.keyed = Some(keyed);
                } else {
                    self.read.operation = Some(self.operation(parent, index)?);
                }
            }
            E::Call(fun, [first, ..]) if first.hir_id == expr.hir_id => {
                let target = direct_function(self.check, fun)?;
                if tcx.trait_of_assoc(target).is_some() || track_caller(tcx, target) {
                    return None;
                }
                if let Some((site, op)) = self.text_read(target, parent) {
                    self.read.text.insert(site, op);
                    return Some(());
                }
                if !self.read.forwarded.iter().any(|(id, _)| *id == target) {
                    let nested = tcx.hir_maybe_body_owned_by(target.as_local()?)?;
                    IndexedRead::scan(self.types, nested, self.read.owner, self.chain)?;
                }
                self.read.forwarded.insert((target, expr.hir_id));
            }
            _ => return None,
        }
        Some(())
    }
}

impl<'tcx> Visitor<'tcx> for Proof<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if self.invalid {
            return;
        }
        if let E::Closure(closure) = expr.kind
            && self
                .types
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .any(|capture| capture.get_root_variable() == self.binding)
        {
            self.invalid = true;
            return;
        }
        if matches!(expr.kind, E::Path(ref path)
            if self.check.qpath_res(path, expr.hir_id) == Res::Local(self.binding))
        {
            self.invalid = self.use_of(expr).is_none();
        } else {
            intravisit::walk_expr(self, expr);
        }
    }
}

impl<'tcx> IndexedRead<'tcx> {
    pub(crate) fn prove(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        ty: Ty<'tcx>,
    ) -> Option<Self> {
        let ty::Ref(_, target, hir::Mutability::Not) = *ty.kind() else {
            return None;
        };
        let ty::Adt(def, args) = *target.kind() else {
            return None;
        };
        if !def.is_struct()
            || args.types().next().is_some()
            || args.consts().next().is_some()
            || !(types.is_partial_view(target) || types.rc_identity_input(ty))
        {
            return None;
        }
        Self::scan(types, body, def.did(), &mut HashSet::new())
    }

    fn scan(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        owner: DefId,
        chain: &mut HashSet<hir::BodyId>,
    ) -> Option<Self> {
        let check = types.tcx.typeck_body(body.id());
        let param = body.params.first()?.pat;
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = param.kind else {
            return None;
        };
        let ty::Ref(_, ty, hir::Mutability::Not) = *check.pat_ty(param).kind() else {
            return None;
        };
        if ty.ty_adt_def()?.did() != owner
            || track_caller(types.tcx, binding.owner.def_id.to_def_id())
            || !chain.insert(body.id())
        {
            return None;
        }
        let mut proof = Proof {
            types,
            body,
            check,
            binding,
            chain,
            invalid: false,
            read: Self {
                owner,
                operation: None,
                keyed: None,
                text: HashMap::new(),
                forwarded: HashSet::new(),
            },
        };
        proof.visit_expr(body.value);
        proof.chain.remove(&body.id());
        let read = proof.read;
        (!proof.invalid
            && (read.operation.is_some()
                || read.keyed.is_some()
                || !read.text.is_empty()
                || !read.forwarded.is_empty()))
        .then_some(read)
    }

    pub(super) fn forwards(&self, next: &Self, target: DefId, args: &[&Expr<'_>]) -> bool {
        self.owner == next.owner
            && args
                .first()
                .is_some_and(|arg| self.forwarded.contains(&(target, arg.hir_id)))
    }

    pub(crate) fn input(&self, types: &Types<'tcx>) -> String {
        let name = format!(
            "BaIndexedRead{}_{}",
            self.owner.krate.as_u32(),
            self.owner.index.as_u32()
        );
        types
            .witness_declarations
            .borrow_mut()
            .entry(name.clone())
            .or_insert_with(|| format!("@derive(Copy)\npub struct {name} {{ token: u64 }}"));
        name
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn indexed_read(&mut self, operation: &Operation<'tcx>, output: Ty<'tcx>) -> Code {
        let (receiver, input) = &self.program.functions[&self.key].params[0];
        let getter = operation.getter;
        let convert = operation.convert;
        let service = format!(
            "{input}Get{}_{}As{}_{}",
            getter.krate.as_u32(),
            getter.index.as_u32(),
            convert.krate.as_u32(),
            convert.index.as_u32()
        );
        if self.unique_local(service.clone()) != service {
            return Err("shadowed indexed read service".into());
        }
        let result = self.ty(output)?;
        let decl = format!(
            "pub service {service} {{\n    // {}(&{}(receiver, index)), None on unwind\n    fn run(token: u64, index: u64) -> Option<{result}>;\n}}",
            self.tcx.def_path_str(convert),
            self.tcx.def_path_str(getter),
        );
        if self
            .program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.clone())
            .or_insert_with(|| decl.clone())
            != &decl
        {
            return Err("conflicting indexed read service".into());
        }
        self.effects.needs.insert(service.clone());
        let index = self.expr(operation.index)?;
        Ok(format!(
            "(match {service}.run({receiver}.token, {index}) {{ .Some(value) => value, .None => {{ assert false }} }})"
        ))
    }
}
