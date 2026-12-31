//! A local drop guard stores the contents of a Cell while cloning them.
//! Split the guard into the original receiver and a separate Option. The
//! guard's reference must stay live and cannot be a copied owner snapshot.
use super::*;

pub(crate) struct Guard {
    restore: DefId,
    binding: (HirId, rustc_span::Ident),
    cell: String,
    separator: String,
    pair: bool,
    dropping: bool,
}

impl Guard {
    pub(super) fn prove<'tcx>(
        types: &Types<'tcx>,
        key: Key<'tcx>,
        sig: ty::FnSig<'tcx>,
        f: &mut Function<'tcx>,
    ) -> Option<Self> {
        let tcx = types.tcx;
        let &[receiver] = sig.inputs() else {
            return None;
        };
        let ty::Ref(_, ty, mode) = *receiver.kind() else {
            return None;
        };
        let dropping = mode == Mutability::Mut;
        let clone = if dropping {
            let guard = ty.ty_adt_def()?;
            if !guard.did().is_local() || guard.destructor(tcx)?.did != key.id {
                return None;
            }
            tcx.parent(guard.did())
        } else {
            key.id
        };
        if tcx.def_kind(clone) != DefKind::AssocFn
            || track_caller(tcx, clone)
            || tcx.item_name(clone).as_str() != "clone"
            || !tcx.is_lang_item(
                tcx.trait_of_assoc(tcx.opt_associated_item(clone)?.trait_item_def_id()?)?,
                LangItem::Clone,
            )
        {
            return None;
        }
        let owner = normalized_signature(tcx, Key::original(clone))
            .ok()?
            .output();
        let ty::Adt(def, args) = owner.kind() else {
            return None;
        };
        let params: Vec<_> = args.types().collect();
        if !def.did().is_local()
            || !def.is_struct()
            || def.repr().packed()
            || def.has_dtor(tcx)
            || def.non_enum_variant().fields.len() != 2
            || types.is_partial_view(owner)
            || !(1..=2).contains(&params.len())
            || args.consts().next().is_some()
            || params
                != ty::GenericArgs::identity_for_item(tcx, clone)
                    .types()
                    .collect::<Vec<_>>()
        {
            return None;
        }
        let pair = params.len() == 2;
        let body = tcx.hir_body_owned_by(clone.as_local()?);
        let check = tcx.typeck_body(body.id());
        let this = local(body.params.first()?.pat, BindingMode::NONE)?;
        let E::Block(b, None) = body.value.kind else {
            return None;
        };
        let (last, items) = b.stmts.split_last()?;
        if !items.iter().all(|s| matches!(s.kind, St::Item(_))) {
            return None;
        }
        let St::Let(binding) = last.kind else {
            return None;
        };
        let PatKind::Binding(BindingMode::NONE, saved, name_in_rust, None) = binding.pat.kind
        else {
            return None;
        };
        let init = binding.init?;
        let E::Struct(_, [store, into], hir::StructTailExpr::None) = init.kind else {
            return None;
        };
        let ty::Adt(guard, guard_args) = check.expr_ty(init).kind() else {
            return None;
        };
        let restore = guard.destructor(tcx)?.did;
        if !guard.did().is_local()
            || tcx.parent(guard.did()) != clone
            || !guard.is_struct()
            || guard.repr().packed()
            || guard.non_enum_variant().fields.len() != 2
            || guard_args.types().collect::<Vec<_>>() != params
            || guard_args.consts().next().is_some()
            || (dropping && key.id != restore)
            || track_caller(tcx, restore)
            || binding.els.is_some()
            || loan_path_local(check, into.expr)? != this
            || !builtin_reborrow(check.expr_adjustments(into.expr))
        {
            return None;
        }
        let E::MethodCall(_, source, [], _) = store.expr.kind else {
            return None;
        };
        let cell = field(check, source, this)?;
        method(tcx, check, store.expr, "take", None)?;
        let ty::Adt(storage, inner) = check.expr_ty(source).kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Cell, storage.did()) {
            return None;
        }
        let ty::Adt(option, payload) = inner.type_at(0).kind() else {
            return None;
        };
        if !tcx.is_diagnostic_item(sym::Option, option.did())
            || payload.type_at(0)
                != if pair {
                    Ty::new_tup(tcx, &params)
                } else {
                    params[0]
                }
        {
            return None;
        }
        let E::Struct(_, [new, sep], hir::StructTailExpr::None) = b.expr?.kind else {
            return None;
        };
        let E::Call(ctor, [copy]) = new.expr.kind else {
            return None;
        };
        let ty::FnDef(create, _) = *check.expr_ty(ctor).kind() else {
            return None;
        };
        let E::MethodCall(_, original, [], _) = copy.kind else {
            return None;
        };
        method(tcx, check, copy, "clone", tcx.lang_items().clone_trait())?;
        if new.ident.name != cell
            || field(check, sep.expr, this)? != sep.ident.name
            || !matches!(check.expr_ty(sep.expr).kind(),ty::Ref(_,s,Mutability::Not) if s.is_str())
            || !matches!(ctor.kind, E::Path(_))
            || create.krate != storage.did().krate
            || tcx.trait_of_assoc(create).is_some()
            || tcx.item_name(create).as_str() != "new"
            || tcx
                .type_of(tcx.impl_of_assoc(create)?)
                .instantiate_identity()
                .skip_normalization()
                .ty_adt_def()?
                != *storage
            || field(check, original, saved)? != store.ident.name
            || check.expr_ty(original) != inner.type_at(0)
        {
            return None;
        }

        // Require exactly holder.cell.set(self.slot.take()) in Drop. Any
        // other write or read could be visible before the guard leaves scope.
        let drop_body = tcx.hir_body_owned_by(restore.as_local()?);
        let d = tcx.typeck_body(drop_body.id());
        let guard_self = local(drop_body.params.first()?.pat, BindingMode::NONE)?;
        let set = direct_tail(drop_body.value)?;
        let E::MethodCall(_, dest, [take], _) = set.kind else {
            return None;
        };
        let E::Field(holder, dest_field) = dest.kind else {
            return None;
        };
        let E::MethodCall(_, slot, [], _) = take.kind else {
            return None;
        };
        method(tcx, d, set, "set", None)?;
        method(tcx, d, take, "take", None)?;
        if dest_field.name != cell
            || field(d, holder, guard_self)? != into.ident.name
            || field(d, slot, guard_self)? != store.ident.name
            || d.expr_ty(dest).ty_adt_def()? != *storage
            || d.expr_ty(slot).ty_adt_def()? != *option
            || !builtin_reborrow(d.expr_adjustments(dest))
        {
            return None;
        }

        let name = types.name(def.did()).ok()?;
        let receiver = if pair {
            format!("{name}<I, F>")
        } else {
            format!("{name}<I>")
        };
        let constraint = if dropping {
            "std.Storable"
        } else {
            "std.Storable + BaCellClone"
        };
        f.generics = vec![format!("I: {constraint}")];
        if pair {
            f.generics.push(format!("F: {constraint}"));
        }
        f.params = vec![("this".into(), receiver.clone())];
        f.effects.mutable.insert(0);
        f.erased_borrows = true;
        if dropping {
            let slot = if pair { "Option<(I, F)>" } else { "Option<I>" };
            f.params.push(("saved".into(), slot.into()));
            f.effects.mutable.insert(1);
            f.output = "()".into();
        } else {
            types
                .witness_declarations
                .borrow_mut()
                .entry("BaCellClone".into())
                .or_insert_with(|| {
                    "pub trait BaCellClone { fn clone_payload(value: Self) -> Self }".into()
                });
            f.output = receiver;
        }
        Some(Self {
            restore,
            binding: (saved, name_in_rust),
            cell: ident(cell),
            separator: ident(sep.ident.name),
            pair,
            dropping,
        })
    }

    pub(super) fn render<'tcx>(
        &self,
        program: &Program<'tcx>,
        lower: &mut Lower<'_, 'tcx>,
    ) -> Code {
        let Self {
            cell, separator, ..
        } = self;
        if self.dropping {
            return Ok(format!(
                "{{
    let original = move saved
    saved = .None
    this.{cell} = move original
}}"
            ));
        }
        let key = Key::original(self.restore);
        let guard = program.functions.get(&key).ok_or("missing drop guard")?;
        if !matches!(&guard.format_iter,Some(Plan::Guard(g)) if g.dropping && g.restore==self.restore)
        {
            return Err("unproven cell restoration".into());
        }
        lower.register_drop_defer(self.binding.0, self.binding.1);
        lower.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![Some(0), None],
        });
        let (args, copy) = if self.pair {
            (
                "I, F",
                "{
            let iter = BaCellClone.clone_payload<I>(item.0)
            let callback = BaCellClone.clone_payload<F>(item.1)
            .Some((move iter, move callback))
        }",
            )
        } else {
            ("I", ".Some(BaCellClone.clone_payload<I>(item))")
        };
        let (restore, owner, slot) = (&guard.name, &guard.params[0].1, &guard.params[1].1);
        Ok(format!(
            "{{
    let saved = move this.{cell}
    this.{cell} = .None
    defer {{ {restore}<{args}>(mut this, mut saved) }}
    let copy: {slot} = match saved {{
        .Some(item) => {copy},
        .None => .None,
    }}
    {owner} {{ {separator}: this.{separator}.clone(), {cell}: move copy }}
}}"
        ))
    }
}
