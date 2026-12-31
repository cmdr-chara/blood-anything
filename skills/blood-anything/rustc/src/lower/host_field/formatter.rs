//! An adapter can keep buffering bytes locally while borrowing a live
//! fmt::Formatter. The host token identifies that same sink until the final
//! flush. Each write returns the host's actual fmt::Result.
use super::*;

struct SinkUses<'tcx> {
    owner: hir::HirId,
    sites: Vec<&'tcx Expr<'tcx>>,
    closure: bool,
}

impl<'tcx> Visitor<'tcx> for SinkUses<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Path(hir::QPath::Resolved(None, path)) = e.kind
            && path.res == Res::Local(self.owner)
        {
            self.sites.push(e);
        }
        self.closure |= matches!(e.kind, E::Closure(..));
        intravisit::walk_expr(self, e);
    }
}

pub(super) fn formatter(tcx: TyCtxt<'_>, ty: Ty<'_>) -> bool {
    matches!(*ty.kind(), ty::Ref(_, t, hir::Mutability::Mut)
        if t.ty_adt_def().is_some_and(|adt| !adt.did().is_local()) && crate::types::fmt_sink(tcx, t))
}

impl HostField {
    pub(crate) fn formatter<'tcx>(
        types: &Types<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        sig: ty::FnSig<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let (&first, rest) = sig.inputs().split_first()?;
        let ty::Ref(_, record, hir::Mutability::Mut) = *first.kind() else {
            return None;
        };
        let ty::Adt(adt, args) = *record.kind() else {
            return None;
        };
        let (ok, error) = result_parts(tcx, sig.output())?;
        if !crate::types::is_io_error(tcx, error.ty_adt_def()?.did())
            || !(ok.is_unit() || ok == tcx.types.usize)
            || !(rest.is_empty()
                || matches!(rest, [bytes]
                if matches!(bytes.kind(), ty::Ref(_, t, hir::Mutability::Not)
                    if matches!(t.kind(), ty::Slice(u) if *u == tcx.types.u8))))
        {
            return None;
        }
        let direct = formatter(tcx, first);
        let mut declarations = vec![(
            "BaFmtSink".to_string(),
            "pub struct BaFmtSink { baHost: u64 }".to_string(),
        )];
        let mut sink = None;
        let input = if direct {
            "BaFmtSink".to_string()
        } else {
            if !adt.did().is_local()
                || !adt.is_struct()
                || adt.has_dtor(tcx)
                || adt.repr().packed()
                || args.types().next().is_some()
                || args.consts().next().is_some()
                || adt.non_enum_variant().fields.len() < 2
            {
                return None;
            }
            let mut fields = Vec::new();
            for field in adt.all_fields() {
                let t = field.ty(tcx, args).skip_normalization();
                let ty = if formatter(tcx, t) && sink.is_none() {
                    sink = Some(field.name);
                    "BaFmtSink".to_string()
                } else if t == tcx.types.usize
                    || matches!(t.kind(), ty::Array(u, _) if *u == tcx.types.u8)
                {
                    types.blood(t).ok()?
                } else {
                    return None;
                };
                fields.push(format!("{}: {ty}", ident(field.name)));
            }
            sink?;
            let input = format!("BaFmtBuffer_{}", types.external_name(adt.did()));
            declarations.push((
                input.clone(),
                format!("pub struct {input} {{ {} }}", fields.join(", ")),
            ));
            input
        };
        let PatKind::Binding(hir::BindingMode::NONE, owner, _, None) =
            body.params.first()?.pat.kind
        else {
            return None;
        };
        let mut uses = SinkUses {
            owner,
            sites: Vec::new(),
            closure: false,
        };
        uses.visit_expr(body.value);
        if uses.closure {
            return None;
        }
        let check = tcx.typeck_body(body.id());
        let mut calls = HashMap::new();
        let mut forwarded = HashMap::new();
        for site in uses.sites {
            if !builtin_reborrow(check.expr_adjustments(site)) {
                return None;
            }
            let hir::Node::Expr(parent) = tcx.parent_hir_node(site.hir_id) else {
                return None;
            };
            match parent.kind {
                E::MethodCall(_, receiver, [text], _)
                    if direct && receiver.hir_id == site.hir_id =>
                {
                    let method = check.type_dependent_def_id(parent.hir_id)?;
                    if method.krate != adt.did().krate
                        || tcx.trait_of_assoc(method).is_some()
                        || tcx.item_name(method).as_str() != "write_str"
                        || tcx
                            .type_of(tcx.impl_of_assoc(method)?)
                            .skip_binder()
                            .ty_adt_def()?
                            != adt
                        || !check.expr_ty(text).peel_refs().is_str()
                        || !builtin_reborrow(check.expr_adjustments(text))
                    {
                        return None;
                    }
                    let result = types.blood(check.expr_ty(parent)).ok()?;
                    let name = "BaFormatterWrite".to_string();
                    declarations.push((name.clone(), format!(
                        "pub service {name} {{\n    fn invoke(token: u64, text: str) -> {result} from {{}};\n}}"
                    )));
                    calls.insert(parent.hir_id, name);
                }
                E::Field(base, name) if !direct && base.hir_id == site.hir_id => {
                    if Some(name.name) == sink {
                        let hir::Node::Expr(call) = tcx.parent_hir_node(parent.hir_id) else {
                            return None;
                        };
                        let E::Call(fun, [arg, _]) = call.kind else {
                            return None;
                        };
                        let ty::FnDef(id, _) = *check.expr_ty(fun).kind() else {
                            return None;
                        };
                        if !id.is_local()
                            || tcx.def_kind(id) != DefKind::Fn
                            || !matches!(fun.kind, E::Path(_))
                            || arg.hir_id != parent.hir_id
                            || !builtin_reborrow(check.expr_adjustments(arg))
                            || !formatter(tcx, check.expr_ty_adjusted(arg))
                            || !formatter(
                                tcx,
                                *tcx.fn_sig(id)
                                    .instantiate_identity()
                                    .skip_normalization()
                                    .skip_binder()
                                    .inputs()
                                    .first()?,
                            )
                        {
                            return None;
                        }
                        forwarded.insert(arg.hir_id, ("BaFmtSink".into(), 2));
                    }
                }
                E::MethodCall(_, receiver, args, _)
                    if !direct && receiver.hir_id == site.hir_id =>
                {
                    let method = check.type_dependent_def_id(parent.hir_id)?;
                    let env = ty::TypingEnv::post_analysis(tcx, body.id().hir_id.owner.def_id);
                    let instance =
                        ty::Instance::try_resolve(tcx, env, method, check.node_args(parent.hir_id))
                            .ok()??;
                    if !instance.def_id().is_local()
                        || !formatter_owner(tcx, instance.def_id(), adt)
                    {
                        return None;
                    }
                    forwarded.insert(site.hir_id, (input.clone(), 1 + args.len()));
                }
                _ => return None,
            }
        }
        if calls.is_empty() && forwarded.is_empty() {
            return None;
        }
        Self {
            input,
            calls,
            forwarded,
        }
        .register(types, declarations)
    }
}

fn formatter_owner<'tcx>(tcx: TyCtxt<'tcx>, id: DefId, owner: ty::AdtDef<'tcx>) -> bool {
    matches!(tcx.fn_sig(id).instantiate_identity().skip_normalization().skip_binder().inputs().first(),
        Some(t) if matches!(t.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if inner.ty_adt_def() == Some(owner)))
}
