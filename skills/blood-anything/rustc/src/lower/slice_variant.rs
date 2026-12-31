//! A consuming generic input cannot store a slice. Move a sole eager Into
//! conversion to the call site and pass the resulting shared enum by read.
use super::*;
use crate::types::{Types, shared_slice};

pub(crate) fn slice_variant_type<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> bool {
    let ty::Adt(def, args) = *ty.kind() else {
        return false;
    };
    def.did().is_local()
        && def.is_enum()
        && !def.variants().is_empty()
        && args.len() == 1
        && args[0].as_region().is_some()
        && types.is_copy(ty)
        && !types.is_partial_view(ty)
        && def.variants().iter().all(|variant| {
            if variant.fields.len() != 1 {
                return false;
            }
            let t = variant
                .fields
                .iter()
                .next()
                .unwrap()
                .ty(types.tcx, args)
                .skip_normalization();
            shared_slice(t)
                && matches!(t.peel_refs().kind(), ty::Slice(s) if s.is_integral() && !wide_int(*s))
        })
}

pub(crate) fn slice_variant_param<'tcx>(
    types: &Types<'tcx>,
    body: &'tcx hir::Body<'tcx>,
    sig: ty::FnSig<'tcx>,
) -> Option<(u32, usize, hir::HirId, Ty<'tcx>)> {
    let E::Block(block, None) = body.value.kind else {
        return None;
    };
    let StmtKind::Let(first) = block.stmts.first()?.kind else {
        return None;
    };
    let init = first.init?;
    let E::MethodCall(_, receiver, [], _) = init.kind else {
        return None;
    };
    let tcx = types.tcx;
    let check = tcx.typeck_body(body.id());
    let method = check.type_dependent_def_id(init.hir_id)?;
    let owner = tcx.trait_of_assoc(method)?;
    if !tcx.is_diagnostic_item(sym::Into, owner)
        || !check.expr_adjustments(receiver).is_empty()
        || !check.expr_adjustments(init).is_empty()
        || first.els.is_some()
    {
        return None;
    }
    let ty::Param(param) = *check.expr_ty(receiver).kind() else {
        return None;
    };
    let index = param.index;
    let id = body.id().hir_id.owner.def_id.to_def_id();
    if index as usize + 1 != tcx.generics_of(id).count() {
        return None;
    }
    let E::Path(ref path) = receiver.kind else {
        return None;
    };
    let Res::Local(binding) = check.qpath_res(path, receiver.hir_id) else {
        return None;
    };
    let input = body
        .params
        .iter()
        .position(|p| by_value(p.pat) == Some(binding))?;
    let dest = check.expr_ty(init);
    if !slice_variant_type(types, dest)
        || !sig.inputs().get(input)?.is_param(index)
        || sig.inputs_and_output.iter().enumerate().any(|(i, t)| {
            i != input
                && t.walk()
                    .filter_map(|arg| arg.as_type())
                    .any(|t| t.is_param(index))
        })
        || types.borrowed(sig.output())
    {
        return None;
    }
    // Without a Copy or Clone bound the consumed binding cannot be reused.
    let mut found = false;
    for clause in tcx.param_env(id).caller_bounds() {
        let Some(bound) = clause.as_trait_clause() else {
            continue;
        };
        let b = bound.skip_binder();
        if !b.self_ty().is_param(index) || tcx.lang_items().sized_trait() == Some(b.def_id()) {
            continue;
        }
        if b.def_id() != owner
            || found
            || b.polarity != ty::ClausePolarity::Positive
            || tcx.erase_and_anonymize_regions(b.trait_ref.args.type_at(1))
                != tcx.erase_and_anonymize_regions(dest)
        {
            return None;
        }
        found = true;
    }
    found.then_some((index, input, init.hir_id, dest))
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn slice_variant_call(
        &mut self,
        key: Key<'tcx>,
        instantiation: Option<ty::GenericArgsRef<'tcx>>,
    ) -> Result<Option<(usize, String)>, String> {
        let tcx = self.tcx;
        let f = &self.program.functions[&key];
        let Some((index, input_index, _, dest)) = f.slice_variant else {
            return Ok(None);
        };
        let unsupported = "ambiguous borrowed Into conversion";
        let source = instantiation
            .and_then(|args| args.get(index as usize))
            .and_then(|arg| arg.as_type())
            .ok_or(unsupported)?;
        if !shared_slice(source) || source.has_non_region_param() {
            return Err(unsupported.into());
        }
        let from = tcx.get_diagnostic_item(sym::From).ok_or(unsupported)?;
        let method = tcx
            .associated_items(from)
            .in_definition_order()
            .find(|it| it.name().as_str() == "from")
            .ok_or(unsupported)?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let site = tcx.mk_args(&[dest.into(), source.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, method.def_id, site)
            .ok()
            .flatten()
            .ok_or(unsupported)?;
        let ty::InstanceKind::Item(id) = instance.def else {
            return Err(unsupported.into());
        };
        if !id.is_local() || track_caller(tcx, id) {
            return Err(unsupported.into());
        }
        let target = Key::original(id);
        let convert = self.program.functions.get(&target).ok_or(unsupported)?;
        // Only a direct variant constructor can observe this snapshot.
        let body = tcx.hir_body_owned_by(id.expect_local());
        let check = tcx.typeck(id.expect_local());
        let [input] = body.params else {
            return Err(unsupported.into());
        };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = input.pat.kind else {
            return Err(unsupported.into());
        };
        let Some(tail) = crate::program::direct_tail(body.value) else {
            return Err(unsupported.into());
        };
        let E::Call(fun, [arg]) = tail.kind else {
            return Err(unsupported.into());
        };
        if !matches!(arg.kind,E::Path(ref path) if check.qpath_res(path, arg.hir_id) == Res::Local(binding))
            || !crate::program::builtin_reborrow(check.expr_adjustments(arg))
            || check.expr_ty(arg).peel_refs() != check.expr_ty_adjusted(arg).peel_refs()
            || !matches!(fun.kind,E::Path(ref path) if matches!(check.qpath_res(path, fun.hir_id), Res::Def(DefKind::Ctor(..), _)))
            || convert.todo.is_some()
            || !convert.generics.is_empty()
            || convert.params.len() != 1
            || convert.params[0].1 != self.program.types.signature_type(source)?
            || convert.output != self.ty(dest)?
            || convert.error.is_some()
            || !convert.effects.mutable.is_empty()
            || !convert.effects.needs.is_empty()
        {
            return Err(unsupported.into());
        }
        self.calls.push(Call {
            target,
            handles_error: false,
            origins: vec![None],
        });
        Ok(Some((input_index, convert.name.clone())))
    }
}

use crate::program::{entry_fold::by_value, strip_trivial_hir};

fn literal(expr: &Expr<'_>, value: u128) -> bool {
    matches!(expr.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() == value))
}

impl<'tcx> Lower<'_, 'tcx> {
    // When the cast fails, reconstruct exactly u16::from_ne_bytes for
    // every adjacent pair. A partial last chunk must still trap.
    fn native_pair_copy(&self, source: hir::HirId, collect: &'tcx Expr<'tcx>) -> Option<()> {
        let E::MethodCall(_, map, [], _) = collect.kind else {
            return None;
        };
        let E::MethodCall(_, chunks, [callback], _) = map.kind else {
            return None;
        };
        let E::MethodCall(_, bytes, [width], _) = chunks.kind else {
            return None;
        };
        let E::Closure(closure) = callback.kind else {
            return None;
        };
        let body = self.tcx.hir_body(closure.body);
        let [param] = body.params else { return None };
        let chunk = by_value(param.pat)?;
        let E::Call(fun, [array]) = body.value.kind else {
            return None;
        };
        let E::Array([lo, hi]) = array.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let index = |item: &Expr<'tcx>, at| {
            matches!(item.kind,E::Index(base,n,_) if self.expr_local(base) == Some(chunk)
                && literal(n,at) && matches!(self.check.expr_ty(base).peel_refs().kind(),ty::Slice(s) if *s == self.tcx.types.u8)
                && self.check.expr_ty(n) == self.tcx.types.usize)
        };
        (self.program.types.vec_element(self.check.expr_ty(collect)) == Some(self.tcx.types.u16)
            && self.iterator_method(collect, "collect")
            && self.iterator_method(map, "map")
            && self.inherent_slice_method(
                self.check.type_dependent_def_id(chunks.hir_id)?,
                &["chunks"],
            )
            && self.expr_local(bytes)? == source
            && crate::program::builtin_reborrow(self.check.expr_adjustments(bytes))
            && literal(width, 2)
            && self.tcx.closure_captures(closure.def_id).is_empty()
            && matches!(fun.kind, E::Path(_))
            && self.integer_impl(id)? == self.tcx.types.u16
            && self.tcx.item_name(id).as_str() == "from_ne_bytes"
            && index(lo, 0)
            && index(hi, 1))
        .then_some(())
    }

    // Both branches must feed the same variant into the same local call
    // with identical, effect-free operands. A result bearing a loan could
    // expose whether the cast shared the original storage.
    fn same_consumer(
        &self,
        cast: &'tcx Expr<'tcx>,
        fallback: &'tcx Expr<'tcx>,
        alt: hir::HirId,
    ) -> Option<()> {
        let body = self.tcx.hir_body_owned_by(self.id.as_local()?);
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let StmtKind::Let(local) = block.stmts.last()?.kind else {
            return None;
        };
        let E::Match(_, arms, MatchSource::Normal) = local.init?.kind else {
            return None;
        };
        let tail = block.expr?;
        let E::MethodCall(_, this, [data, args @ ..], _) = tail.kind else {
            return None;
        };
        let E::MethodCall(_, other, [copy, rest @ ..], _) = fallback.kind else {
            return None;
        };
        let target = self.check.type_dependent_def_id(tail.hir_id)?;
        if !target.is_local()
            || track_caller(self.tcx, target)
            || local.els.is_some()
            || self.tcx.trait_of_assoc(target).is_some()
            || self.check.type_dependent_def_id(fallback.hir_id)? != target
            || self.check.node_args(tail.hir_id) != self.check.node_args(fallback.hir_id)
            || !arms
                .iter()
                .any(|a| strip_trivial_hir(a.body).hir_id == cast.hir_id)
            || self.expr_local(this)? != self.expr_local(other)?
            || ![this, other]
                .iter()
                .all(|e| crate::program::builtin_reborrow(self.check.expr_adjustments(e)))
            || self.expr_local(data)? != by_value(local.pat)?
            || self.expr_local(copy)? != alt
            || ![data, copy]
                .iter()
                .all(|e| self.check.expr_adjustments(e).is_empty())
            || self.program.types.borrowed(self.check.expr_ty(tail))
            || args.len() != rest.len()
            || !args.iter().zip(rest).all(|(a, b)| {
                self.expr_local(a).is_some()
                    && self.expr_local(a) == self.expr_local(b)
                    && self.check.expr_adjustments(a).is_empty()
                    && self.check.expr_adjustments(b).is_empty()
                    && self.program.types.is_copy(self.check.expr_ty(a))
            })
        {
            return None;
        }
        Some(())
    }

    pub(super) fn native_slice_fallback(
        &self,
        cast: &'tcx Expr<'tcx>,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::Call(fun, [input]) = head.kind else {
            return None;
        };
        let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        let tcx = self.tcx;
        if !matches!(fun.kind, E::Path(_))
            || !pod::verified_bytemuck(tcx, id, "bytemuck::try_cast_slice")
            || args.skip_binder().type_at(0) != tcx.types.u8
            || args.skip_binder().type_at(1) != tcx.types.u16
            || !shared_slice(self.check.expr_ty(input))
            || !matches!(self.check.expr_ty(input).peel_refs().kind(), ty::Slice(s) if *s == tcx.types.u8)
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(input))
            || !slice_variant_type(&self.program.types, self.check.expr_ty(cast))
        {
            return None;
        }
        let [ok, err] = arms else { return None };
        let hit = by_value(self.variant_field(ok.pat, crate::LangItem::ResultOk)?)?;
        let failure = self.variant_field(err.pat, crate::LangItem::ResultErr)?;
        if ok.guard.is_some()
            || err.guard.is_some()
            || !(matches!(failure.kind, PatKind::Wild) || by_value(failure).is_some())
        {
            return None;
        }
        let E::Call(ctor, [value]) = ok.body.kind else {
            return None;
        };
        let E::Block(block, None) = err.body.kind else {
            return None;
        };
        let [create, wrap, ret] = block.stmts else {
            return None;
        };
        let StmtKind::Let(vec) = create.kind else {
            return None;
        };
        let StmtKind::Let(variant) = wrap.kind else {
            return None;
        };
        let StmtKind::Semi(exit) = ret.kind else {
            return None;
        };
        let E::Ret(Some(fallback)) = exit.kind else {
            return None;
        };
        let E::Call(alt, [borrow]) = variant.init?.kind else {
            return None;
        };
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, buf) = borrow.kind else {
            return None;
        };
        let constructor = |e: &Expr<'tcx>| {
            let E::Path(ref path) = e.kind else {
                return None;
            };
            let Res::Def(DefKind::Ctor(..), id) = self.check.qpath_res(path, e.hir_id) else {
                return None;
            };
            Some(id)
        };
        if block.expr.is_some()
            || vec.els.is_some()
            || variant.els.is_some()
            || constructor(ctor)? != constructor(alt)?
            || self.expr_local(value)? != hit
            || !crate::program::builtin_reborrow(self.check.expr_adjustments(value))
            || self.check.expr_ty(value).peel_refs()
                != self.check.expr_ty_adjusted(value).peel_refs()
            || self.expr_local(buf)? != by_value(vec.pat)?
            || self.check.expr_ty(variant.init?) != self.check.expr_ty(cast)
        {
            return None;
        }
        self.native_pair_copy(self.expr_local(input)?, vec.init?)?;
        self.same_consumer(cast, fallback, by_value(variant.pat)?)?;
        Some((input, ok.body))
    }

    pub(super) fn native_slice_snapshot(
        &mut self,
        input: &'tcx Expr<'tcx>,
        ctor: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Call(fun, [_]) = ctor.kind else {
            return Err("slice variant".into());
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Err("slice variant".into());
        };
        let bytes = self.unique_local("baNativeBytes".into());
        let words = self.unique_local("baNativeWords".into());
        let at = self.unique_local("baNativeAt".into());
        let value = self.scalar_from_bytes(
            self.tcx.types.u16,
            &bytes,
            Some(&at),
            self.big_endian_bytes("from_ne_bytes"),
        )?;
        let variant = ident(self.tcx.item_name(self.tcx.parent(id)));
        // The returned slice is used by the tail call after the match.
        // Its owner must live in the enclosing function.
        if self.in_closure
            || self
                .prologues
                .iter()
                .any(|line| line.starts_with(&format!("let {words}:")))
        {
            return Err("nested slice conversion".into());
        }
        self.prologues.push(format!("let {words}: Vec<u16> = []"));
        Ok(block(&[
            format!("let {bytes}: [u8] = {}", self.expr(input)?),
            format!("let {at}: u64 = 0u64"),
            format!("while {at} < {bytes}.len() {{ {words}.push({value}); {at} = {at} + 2u64 }}"),
            format!(
                "{}.{variant} {{ field0: ({words}[..]).clone() }}",
                self.constructor_name(ctor)?
            ),
        ]))
    }
}
