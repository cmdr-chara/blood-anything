//! Defunctionalize a private record's boxed Fn field when every initializer
//! boxes a local function item and every projection is an immediate call.
//! The tag has no environment or drop glue. Ordinary direct call edges keep
//! the effects of each possible target visible to the caller.
use super::*;
use crate::types::Types;
use hir::intravisit::Visitor;
use rustc_span::Symbol;

pub(crate) struct BoxedCallback {
    pub name: String,
    targets: Vec<DefId>,
}

fn item<'tcx>(
    tcx: TyCtxt<'tcx>,
    check: &TypeckResults<'tcx>,
    initializer: &Expr<'tcx>,
) -> Option<DefId> {
    let E::Call(ctor, [value]) = initializer.kind else {
        return None;
    };
    let ty::FnDef(new, _) = *check.expr_ty(ctor).kind() else {
        return None;
    };
    let ty::FnDef(id, args) = *check.expr_ty(value).kind() else {
        return None;
    };
    if !matches!(ctor.kind, E::Path(_))
        || !tcx.is_diagnostic_item(sym::box_new, new)
        || !matches!(value.kind, E::Path(ref path)
            if check.qpath_res(path, value.hir_id) == Res::Def(DefKind::Fn, id))
        || !id.is_local()
        || !args.skip_binder().is_empty()
        || track_caller(tcx, id)
        || !check.expr_adjustments(value).is_empty()
    {
        return None;
    }
    let sig = normalized_signature(tcx, Key::original(id)).ok()?;
    let scalar = |t: Ty<'_>| (t.is_numeric() || t.is_bool()) && !wide_int(t);
    (matches!(sig.inputs(), [input] if scalar(*input)) && scalar(sig.output())).then_some(id)
}

struct Uses<'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    owner: DefId,
    field: Symbol,
    targets: Vec<DefId>,
    valid: bool,
}

impl<'tcx> Visitor<'tcx> for Uses<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if !self.valid {
            return;
        }
        match e.kind {
            E::Struct(_, fields, tail)
                if self
                    .check
                    .expr_ty(e)
                    .ty_adt_def()
                    .is_some_and(|d| d.did() == self.owner) =>
            {
                let Some(target) = fields
                    .iter()
                    .find(|f| f.ident.name == self.field)
                    .and_then(|f| item(self.tcx, self.check, f.expr))
                else {
                    self.valid = false;
                    return;
                };
                self.valid = matches!(tail, hir::StructTailExpr::None);
                if !self.targets.contains(&target) {
                    self.targets.push(target);
                }
            }
            E::Field(base, name)
                if name.name == self.field
                    && self
                        .check
                        .expr_ty_adjusted(base)
                        .peel_refs()
                        .ty_adt_def()
                        .is_some_and(|d| d.did() == self.owner) =>
            {
                self.valid = matches!(self.tcx.parent_hir_node(e.hir_id), hir::Node::Expr(parent)
                    if matches!(parent.kind, E::Call(fun, [_]) if fun.hir_id == e.hir_id));
            }
            _ => {}
        }
        intravisit::walk_expr(self, e);
    }

    fn visit_pat(&mut self, p: &'tcx Pat<'tcx>) {
        if let PatKind::Struct(_, fields, _) = p.kind
            && fields.iter().any(|f| f.ident.name == self.field)
            && self
                .check
                .pat_ty(p)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|d| d.did() == self.owner)
        {
            self.valid = false;
        }
        intravisit::walk_pat(self, p);
    }
}

impl<'tcx> Types<'tcx> {
    pub(crate) fn register_boxed_callbacks(
        &mut self,
        data: &[DefId],
        bodies: &[DefId],
        mut unique: impl FnMut(String) -> String,
    ) -> Vec<String> {
        let tcx = self.tcx;
        let mut declarations = Vec::new();
        for &owner in data {
            if tcx.def_kind(owner) != DefKind::Struct
                || tcx.visibility(owner).is_public()
                || tcx.adt_def(owner).has_dtor(tcx)
                || tcx.adt_def(owner).non_enum_variant().ctor.is_some()
            {
                continue;
            }
            for field in tcx.adt_def(owner).all_fields() {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate_identity()
                    .skip_normalization();
                let ty::Adt(def, args) = *ty.kind() else {
                    continue;
                };
                if !def.is_box()
                    || !self.global_allocator(args)
                    || !dynamic(args.type_at(0))
                        .is_some_and(|id| tcx.is_lang_item(id, crate::LangItem::Fn))
                {
                    continue;
                }
                let mut targets = Vec::new();
                for &id in bodies {
                    let Some(body) = tcx.hir_maybe_body_owned_by(id.expect_local()) else {
                        continue;
                    };
                    let mut uses = Uses {
                        tcx,
                        check: tcx.typeck_body(body.id()),
                        owner,
                        field: field.name,
                        targets,
                        valid: true,
                    };
                    uses.visit_body(body);
                    if !uses.valid {
                        targets = Vec::new();
                        break;
                    }
                    targets = uses.targets;
                }
                if targets.is_empty() {
                    continue;
                }
                let name = unique(format!(
                    "BaCallback_{}_{}",
                    tcx.item_name(owner),
                    field.name
                ));
                let variants = (0..targets.len())
                    .map(|i| format!("Item{i}"))
                    .collect::<Vec<_>>();
                declarations.push(format!(
                    "@derive(Copy)\npub enum {name} {{ {} }}",
                    variants.join(", ")
                ));
                self.boxed_callbacks
                    .insert((owner, field.name), BoxedCallback { name, targets });
            }
        }
        declarations
    }

    fn boxed_callback(&self, ty: Ty<'tcx>, name: Symbol) -> Option<&BoxedCallback> {
        self.boxed_callbacks
            .get(&(ty.peel_refs().ty_adt_def()?.did(), name))
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub(super) fn boxed_callback_field(
        &self,
        ty: Ty<'tcx>,
        field: &hir::ExprField<'tcx>,
    ) -> Option<Code> {
        let callback = self.program.types.boxed_callback(ty, field.ident.name)?;
        let Some(index) = item(self.tcx, self.check.raw, field.expr)
            .and_then(|target| callback.targets.iter().position(|&id| id == target))
        else {
            return Some(Err("unknown boxed callback".into()));
        };
        Some(Ok(format!(
            "{}: {}.Item{index}",
            ident(field.ident),
            callback.name
        )))
    }

    pub(super) fn boxed_callback_call(
        &mut self,
        base: &'tcx Expr<'tcx>,
        field: Symbol,
        arg: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let callback = self
            .program
            .types
            .boxed_callback(self.check.expr_ty_adjusted(base), field)?;
        Some((|| {
            if self.expr_local(base).is_none()
                || self.check.expr_ty(base).peel_refs()
                    != self.check.expr_ty_adjusted(base).peel_refs()
            {
                return Err("unsupported boxed callback receiver".into());
            }
            let owner = self.expr(base)?;
            let argument = self.value(arg)?;
            let param = self.unique_local(format!("baCallbackArg{}", arg.hir_id.local_id.as_u32()));
            let mut arms = Vec::new();
            for (index, &target) in callback.targets.iter().enumerate() {
                let call = self.callback(target, ty::GenericArgs::empty(), &[&param], false)?;
                arms.push(format!(".Item{index} => {call}"));
            }
            Ok(block(&[
                format!(
                    "let {param}: {} = {argument}",
                    self.ty(self.check.expr_ty_adjusted(arg))?
                ),
                format!("match {owner}.{} {{ {} }}", ident(field), arms.join(", ")),
            ]))
        })())
    }
}
