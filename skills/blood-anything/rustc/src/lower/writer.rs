use super::*;

fn format_writer(tcx: TyCtxt<'_>, tr: DefId) -> bool {
    tcx.crate_name(tr.krate).as_str() == "core"
        && matches!(
            tcx.def_path_str(tr).as_str(),
            "core::fmt::Write" | "std::fmt::Write"
        )
}

// A fmt::Write implementor can keep its two borrowed destinations and
// an owned error slot in three separate mutable places. A method must
// never observe the carrier itself or replace either reference.
pub(crate) fn writer_fields<'tcx>(
    tcx: TyCtxt<'tcx>,
    id: DefId,
    sig: ty::FnSig<'tcx>,
) -> Option<[Ty<'tcx>; 3]> {
    let [receiver, input] = sig.inputs() else {
        return None;
    };
    let ty::Ref(_, inner, hir::Mutability::Mut) = *receiver.kind() else {
        return None;
    };
    let ty::Adt(def, args) = *inner.kind() else {
        return None;
    };
    if !def.did().is_local()
        || !def.is_struct()
        || def.has_dtor(tcx)
        || !matches!(input.kind(), ty::Ref(_, target, hir::Mutability::Not) if target.is_str())
    {
        return None;
    }
    let method = tcx.opt_associated_item(id)?.trait_item_def_id()?;
    let tr = tcx.trait_of_assoc(method)?;
    if !format_writer(tcx, tr) || tcx.item_name(method).as_str() != "write_str" {
        return None;
    }
    let [first, second, status] = def.non_enum_variant().fields.raw.as_slice() else {
        return None;
    };
    let first = first.ty(tcx, args).skip_normalization();
    let second = second.ty(tcx, args).skip_normalization();
    let status = status.ty(tcx, args).skip_normalization();
    if !matches!(first.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        || !matches!(second.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        || !matches!(status.kind(), ty::Adt(opt, args)
            if tcx.is_lang_item(opt.did(), crate::LangItem::Option)
                && args.type_at(0).ty_adt_def().is_some_and(|d| crate::types::is_io_error(tcx, d.did())))
    {
        return None;
    }
    Some([first, second, status])
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(crate) fn writer_body(&mut self, body: &'tcx hir::Body<'tcx>) -> Code {
        struct Fields<'a, 'p, 'tcx> {
            lower: &'a mut Lower<'p, 'tcx>,
            receiver: hir::HirId,
            invalid: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Fields<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                let lower = &mut *self.lower;
                if let E::Field(base, _) = e.kind
                    && lower.expr_local(base) == Some(self.receiver)
                {
                    let index = lower.check.field_index(e.hir_id).as_usize();
                    if !matches!(lower.check.expr_adjustments(base),
                        [a] if matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
                        || index >= 3
                        || index < 2
                            && !matches!(lower.check.expr_adjustments(e),
                        [a,b] if matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)) && matches!(b.kind, Adjust::Borrow(_)))
                    {
                        self.invalid = true;
                        return;
                    }
                    let param = &lower.program.functions[&lower.key].params[[0, 2, 3][index]];
                    lower.expr_substitutions.insert(e.hir_id, param.0.clone());
                    return;
                }
                if lower.expr_local(e) == Some(self.receiver) || matches!(e.kind, E::Closure(..)) {
                    self.invalid = true;
                }
                intravisit::walk_expr(self, e);
            }
        }
        let PatKind::Binding(hir::BindingMode::NONE, receiver, _, None) = body.params[0].pat.kind
        else {
            return Err("writer receiver binding".into());
        };
        let mut scan = Fields {
            lower: self,
            receiver,
            invalid: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, body.value);
        if scan.invalid {
            return Err("unproven writer field loan".into());
        }
        self.expr(body.value)
    }
}

// Display is an operation on a *stream*, not a conversion to a String.
// A caller supplies Display for V. Each fragment must reach the actual
// write_str before Display observes the result and continues formatting.
#[derive(Clone)]
pub(crate) struct DisplayWriter {
    value: String,
    first: String,
    second: String,
}

impl DisplayWriter {
    pub(crate) fn add_bound(&self, generics: &mut Vec<String>, relax: bool) {
        if relax {
            for declaration in &mut *generics {
                if declaration == &format!("{}: BaTrait_core_fmt_Display", self.value) {
                    declaration.clone_from(&self.value);
                }
            }
        }
        generics.push(format!(
            "BaDisplay: BaDisplayTo<{}, {}, {}>",
            self.value, self.first, self.second
        ));
    }

    pub(super) fn identity_site<'tcx>(
        &self,
        caller: &crate::program::Function<'tcx>,
        target: &crate::program::Function<'tcx>,
        site: Option<ty::GenericArgsRef<'_>>,
        suffix: &str,
    ) -> bool {
        let expected = [&self.first, &self.second, &self.value];
        let Some(site) = site else { return false };
        let names = expected.map(String::as_str);
        site.types().count() == 3
            && site.types().zip(names).all(|(ty, name)| {
                matches!(ty.kind(), ty::Param(p)
                if type_param_name(p.name, p.index) == name)
            })
            && [caller, target].iter().all(|f| {
                f.generics
                    .iter()
                    .map(|g| g.split(':').next().unwrap())
                    .eq(names)
            })
            && suffix == format!("<{}>", names.join(", "))
    }
}

struct WriterUses<'a, 'p, 'tcx> {
    lower: &'a Lower<'p, 'tcx>,
    local: hir::HirId,
    status: Vec<hir::HirId>,
    format: Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>,
    invalid: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for WriterUses<'_, '_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Field(base, _)
                if self.lower.expr_local(base) == Some(self.local)
                    && self.lower.check.expr_adjustments(base).is_empty()
                    && self.lower.check.field_index(e.hir_id).as_usize() == 2 =>
            {
                self.status.push(e.hir_id);
            }
            E::MethodCall(_, base, [arg], _)
                if self.format.is_none() && self.lower.expr_local(base) == Some(self.local) =>
            {
                self.format = Some((e, arg));
                self.visit_expr(arg);
            }
            E::Closure(..) => self.invalid = true,
            _ if self.lower.expr_local(e) == Some(self.local) => self.invalid = true,
            _ => intravisit::walk_expr(self, e),
        }
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn writer_binding(
        &mut self,
        b: &'tcx hir::Block<'tcx>,
        local: hir::HirId,
        init: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::Struct(_, [first, second, status], hir::StructTailExpr::None) = init.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(init);
        let tcx = self.tcx;
        let Some(def) = ty.ty_adt_def() else {
            return Ok(None);
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(tcx)
            || !self.key.is_original()
            || ![first, second, status]
                .iter()
                .enumerate()
                .all(|(i, f)| self.check.field_index(f.hir_id).as_usize() == i)
            || !matches!(first.expr.kind, E::AddrOf(_, hir::Mutability::Mut, _))
            || !matches!(second.expr.kind, E::AddrOf(_, hir::Mutability::Mut, _))
            || !matches!(status.expr.kind, E::Path(_))
        {
            return Ok(None);
        }
        let mut scan = WriterUses {
            lower: self,
            local,
            status: Vec::new(),
            format: None,
            invalid: false,
        };
        intravisit::Visitor::visit_block(&mut scan, b);
        let Some((call, arg)) = scan.format else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(call.hir_id) else {
            return Ok(None);
        };
        let Some(tr) = tcx.trait_of_assoc(method) else {
            return Ok(None);
        };
        if !format_writer(tcx, tr) || tcx.item_name(method).as_str() != "write_fmt" {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let args = tcx.mk_args(&[ty.into()]);
        if scan.invalid
            || self.display_writer.is_some()
            || self.check.node_args(call.hir_id).type_at(0) != ty
            || !matches!(ty::Instance::try_resolve(tcx, env, method, args), Ok(Some(i)) if i.def_id() == method)
        {
            return Err("escaped writer or overridden write_fmt".into());
        }
        let write = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| tcx.item_name(item.def_id).as_str() == "write_str")
            .ok_or("missing write_str")?;
        let instance = ty::Instance::try_resolve(tcx, env, write.def_id, args)
            .ok()
            .flatten()
            .ok_or("unresolved writer callback")?;
        let key = Key::original(instance.def_id());
        let target = self
            .program
            .functions
            .get(&key)
            .ok_or("missing writer callback")?;
        if !target.writer_loans
            || !target.error_value
            || tcx
                .associated_items(tcx.parent(key.id))
                .in_definition_order()
                .count()
                != 1
            || target.generics.len() != 2
            || target.params.len() != 4
        {
            return Err("unproven writer callback".into());
        }
        let status_fields = scan.status;
        let (tokens, ctors, operands) = self.fmt_parse_write(arg).ok_or("writer template")?;
        let [value] = operands.values.as_slice() else {
            return Err("writer argument count".into());
        };
        if !matches!(
            tokens.as_slice(),
            [FmtToken::Hole {
                position: 0,
                spec: None
            }]
        ) || !matches!(ctors.as_slice(), [FmtCtor::Display])
            || operands.field_by_ctor != [0]
            || self.expr_local(value).is_none()
            || self.origin(value) != Some(1)
            || !matches!(self.check.expr_ty(value).kind(), ty::Ref(_, t, hir::Mutability::Not) if matches!(t.kind(), ty::Param(_)))
            || !self.check.expr_adjustments(value).is_empty()
        {
            return Err("non-default display arguments".into());
        }
        let mut places = Vec::new();
        let mut types = Vec::new();
        let mut parameters = instance.args.types();
        for field in [first, second] {
            let E::AddrOf(_, hir::Mutability::Mut, place) = field.expr.kind else {
                unreachable!()
            };
            let E::Field(owner, _) = place.kind else {
                return Err("indirect writer destination".into());
            };
            if self.expr_local(owner).is_none()
                || self.origin(owner) != Some(0)
                || !self
                    .check
                    .expr_adjustments(owner)
                    .iter()
                    .all(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)))
                || !(self.check.expr_adjustments(field.expr).is_empty()
                    || matches!(self.check.expr_adjustments(field.expr),
                        [a,b] if matches!(a.kind, Adjust::Deref(DerefAdjustKind::Builtin)) && matches!(b.kind, Adjust::Borrow(_))))
                || self.check.expr_ty(field.expr) != self.check.expr_ty_adjusted(field.expr)
                || !matches!(self.check.expr_ty(place).kind(), ty::Param(_))
                || parameters.next() != Some(self.check.expr_ty(place))
            {
                return Err("computed writer destination".into());
            }
            types.push(self.ty(self.check.expr_ty(place))?);
            places.push(self.expr(place)?);
        }
        if parameters.next().is_some()
            || !target
                .generics
                .iter()
                .map(|g| g.split(':').next().unwrap())
                .eq([target.params[0].1.as_str(), target.params[2].1.as_str()])
            || !matches!(status.expr.kind, E::Path(ref p) if matches!(self.check.qpath_res(p, status.expr.hir_id), Res::Def(hir::def::DefKind::Ctor(..), id) if tcx.is_lang_item(tcx.parent(id), crate::LangItem::OptionNone)))
        {
            return Err("writer substitution or initial status".into());
        }
        let slot = self.unique_local("baStatus".into());
        let v = self.expr(value)?;
        let callback = format!("{}<{}, {}>", target.name, types[0], types[1]);
        let run = format!(
            "BaDisplayTo.run<BaDisplay>({v}, mut {}, mut {}, mut {slot}, {callback})",
            places[0], places[1]
        );
        self.expr_substitutions.insert(call.hir_id, run);
        for id in status_fields {
            self.expr_substitutions.insert(id, slot.clone());
        }
        self.calls.push(Call {
            target: key,
            handles_error: true,
            origins: vec![Some(0), None, Some(0), None],
        });
        self.display_writer = Some(DisplayWriter {
            value: self.ty(self.check.expr_ty(value).peel_refs())?,
            first: types[0].clone(),
            second: types[1].clone(),
        });
        let result = &target.output;
        let status_ty = &target.params[3].1;
        self.program.types.witness_declarations.borrow_mut().insert("BaDisplayTo".into(), format!(
            "pub trait BaDisplayTo<V, W, F> {{\n    fn run(value: V, mut writer: W, mut formatter: F, mut status: {status_ty}, write: fn(mut W, str, mut F, mut {status_ty}) -> {result}) -> {result}\n}}"
        ));
        Ok(Some(format!("let {slot}: {status_ty} = .None")))
    }
}
