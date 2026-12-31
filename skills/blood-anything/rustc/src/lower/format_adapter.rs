//! A local fmt::Write adapter can lend several fields for the duration
//! of write_fmt. Split its write_str receiver into those places and a
//! local error slot. Display drives the callback synchronously, so each
//! fragment observes the writer left by the preceding fragment.
use super::*;
use rustc_span::Symbol;

#[derive(Default)]
pub(super) struct Scoped {
    pub constructors: HashSet<hir::HirId>,
    pub uses: HashMap<hir::HirId, String>,
}

struct Uses<'a, 'b, 'tcx> {
    lower: &'a Lower<'b, 'tcx>,
    binding: hir::HirId,
    error: Symbol,
    reads: Vec<hir::HirId>,
    writes: Vec<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>,
}

impl<'tcx> intravisit::Visitor<'tcx> for Uses<'_, '_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        match expr.kind {
            E::Field(base, field)
                if field.name == self.error
                    && self.lower.expr_local(base) == Some(self.binding) =>
            {
                self.reads.push(expr.hir_id);
            }
            E::MethodCall(_, base, [arg], _)
                if self.lower.expr_local(base) == Some(self.binding) =>
            {
                self.writes.push((expr, arg));
            }
            _ => {}
        }
        intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(super) fn bind_format_adapter(
        &mut self,
        block: &'tcx hir::Block<'tcx>,
        binding: hir::HirId,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::Struct(_, [a, b, slot], hir::StructTailExpr::None) = init.kind else {
            return Ok(false);
        };
        let ty = self.check.expr_ty(init);
        let ty::Adt(def, args) = *ty.kind() else {
            return Ok(false);
        };
        if !self.key.is_original()
            || !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(self.tcx)
            || self.program.global_names.contains("BaStreamDisplay")
            || def.all_fields().count() != 3
            || !self.ceded_field(ty, a.ident.name)
            || !self.ceded_field(ty, b.ident.name)
            || !crate::program::loan_option_none(self.tcx, self.check.raw, slot.expr)
            || !self
                .program
                .types
                .option_payload(self.check.expr_ty(slot.expr))
                .and_then(|ty| ty.ty_adt_def())
                .is_some_and(|d| crate::types::is_io_error(self.tcx, d.did()))
        {
            return Ok(false);
        }
        let [first, second] = args.types().collect::<Vec<_>>()[..] else {
            return Ok(false);
        };
        let mut places = Vec::new();
        let mut origin = None;
        for (field, expected) in [(a, first), (b, second)] {
            let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = field.expr.kind
            else {
                return Ok(false);
            };
            let E::Field(base, name) = place.kind else {
                return Ok(false);
            };
            let Some(index) = self.parameter_index(base) else {
                return Ok(false);
            };
            let Some(declared) = def.all_fields().find(|f| f.name == field.ident.name) else {
                return Ok(false);
            };
            if !matches!(expected.kind(), ty::Param(_))
                || !matches!(declared.ty(self.tcx,args).skip_normalization().kind(),
                    ty::Ref(_, inner, hir::Mutability::Mut) if *inner == expected)
                || !self.program.functions[&self.key]
                    .effects
                    .mutable
                    .contains(&index)
                || self.check.expr_ty(place) != expected
                || !matches!(
                    self.check.expr_ty(base).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                )
                || !crate::program::builtin_reborrow(self.check.expr_adjustments(base))
                || !crate::program::builtin_reborrow(self.check.expr_adjustments(field.expr))
                || origin.is_some_and(|other| other != index)
            {
                return Ok(false);
            }
            origin = Some(index);
            places.push(format!("{}.{}", self.expr(base)?, ident(name)));
        }
        let mut uses = Uses {
            lower: self,
            binding,
            error: slot.ident.name,
            reads: Vec::new(),
            writes: Vec::new(),
        };
        intravisit::walk_block(&mut uses, block);
        let [(call, template)] = uses.writes[..] else {
            return Ok(false);
        };
        let reads = uses.reads;
        if reads.len() + 1 != self.local_use_count(block, binding) {
            return Ok(false);
        }
        let tcx = self.tcx;
        let method = self
            .check
            .type_dependent_def_id(call.hir_id)
            .ok_or("adapter call")?;
        let Some(tr) = tcx.trait_of_assoc(method) else {
            return Ok(false);
        };
        if tcx.item_name(method).as_str() != "write_fmt"
            || tr.is_local()
            || !matches!(
                tcx.def_path_str(tr).as_str(),
                "core::fmt::Write" | "std::fmt::Write"
            )
            || self.check.node_args(call.hir_id).type_at(0) != ty
        {
            return Ok(false);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let write_str = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|it| it.name().as_str() == "write_str")
            .ok_or("formatter writer")?;
        let target =
            ty::Instance::try_resolve(tcx, env, write_str.def_id, tcx.mk_args(&[ty.into()]))
                .ok()
                .flatten()
                .ok_or("formatter writer impl")?;
        let key = Key::original(target.def_id());
        let Some(function) = self.program.functions.get(&key) else {
            return Ok(false);
        };
        let Some(imp) = tcx.trait_impl_of_assoc(key.id) else {
            return Ok(false);
        };
        if !key.id.is_local()
            || tcx.associated_items(imp).in_definition_order().count() != 1
            || !target.args.types().eq([first, second])
            || self
                .program
                .global_names
                .contains(&format!("baWriteParts_{}", function.name))
            || function.params.len() != 2
            || function.generics.len() != 2
            || function.error.is_none()
        {
            return Ok(false);
        }
        let Some((tokens, ctors, operands)) = self.fmt_parse_write(template) else {
            return Ok(false);
        };
        let [value] = operands.values[..] else {
            return Ok(false);
        };
        let data = self.check.expr_ty(value).peel_refs();
        if !matches!(ctors[..], [FmtCtor::Display])
            || !matches!(
                tokens[..],
                [FmtToken::Hole {
                    position: 0,
                    spec: None
                }]
            )
            || !matches!(data.kind(), ty::Param(_))
            || self.expr_local_through_refs(value).is_none()
        {
            return Ok(false);
        }
        let value = self.expr(value)?;
        let error = self.unique_local("baFormatError".into());
        let text = self.unique_local("baFragment".into());
        let fields = [a, b, slot].map(|f| ident(f.ident));
        let arguments = format!("mut {}, mut {}, mut {error}, {text}", places[0], places[1]);
        let write = format!(
            "baWriteParts_{}<{}, {}>({arguments})",
            function.name,
            self.ty(first)?,
            self.ty(second)?
        );
        let name = "BaStreamDisplay";
        self.method_witnesses
            .push((Symbol::intern(name), tcx.mk_args(&[data.into()])));
        self.program.types.witness_declarations.borrow_mut().insert(name.into(),
            "pub trait BaStreamDisplay {\n    fn render(value: Self, emit: (str) -> bool) -> bool\n}".into());
        let parts = &self.program.functions[&self.key].write_parts;
        let helper = (key, fields);
        if parts.get_or_init(|| helper.clone()) != &helper {
            return Err("multiple formatter adapter layouts".into());
        }
        self.calls.push(Call {
            target: key,
            handles_error: true,
            origins: vec![origin, None],
        });
        lines.push(format!("let {error}: Option<BaIoError> = .None"));
        self.format_adapters.constructors.insert(init.hir_id);
        for id in reads {
            self.format_adapters.uses.insert(id, error.clone());
        }
        let result = self.ty(self.check.expr_ty(call))?;
        let err = self.ty(result_parts(tcx, self.check.expr_ty(call))
            .ok_or("formatter result")?
            .1)?;
        let output = self.unique_local("baFormatResult".into());
        let invoke = format!(
            "{{ let {output}: {result} = if {name}.render({value}, {{ ({text}: str) -> bool => {{
    match (try {write}) {{ .Ok(()) => true, .Err(_) => false }}
}} }}) {{ .Ok(()) }} else {{ .Err({err} {{}}) }}
{output} }}"
        );
        self.format_adapters.uses.insert(call.hir_id, invoke);
        self.std_results.insert(call.hir_id);
        Ok(true)
    }
}
