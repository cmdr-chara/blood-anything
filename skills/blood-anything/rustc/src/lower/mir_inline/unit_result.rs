use super::*;
use mir::visit::{PlaceContext, Visitor};

pub(super) struct Plan {
    pub erased: HashSet<mir::Local>,
}

#[derive(Default)]
struct Uses(HashMap<mir::Local, usize>);

impl<'tcx> Visitor<'tcx> for Uses {
    fn visit_local(&mut self, local: mir::Local, context: PlaceContext, _: mir::Location) {
        if context.is_use() {
            *self.0.entry(local).or_default() += 1;
        }
    }
}

impl<'tcx> MirInline<'_, '_, 'tcx> {
    pub(super) fn unit_result_tag(&self, value: &mir::Rvalue<'tcx>) -> Option<bool> {
        let mir::Rvalue::Aggregate(kind, _) = value else {
            return None;
        };
        let mir::AggregateKind::Adt(id, variant, ..) = **kind else {
            return None;
        };
        let id = self.tcx().adt_def(id).variant(variant).def_id;
        if self.tcx().is_lang_item(id, LangItem::ResultOk) {
            Some(true)
        } else if self.tcx().is_lang_item(id, LangItem::ResultErr) {
            Some(false)
        } else {
            None
        }
    }

    // A direct unwrap observes the tag of Result<(), E>. Retain every
    // ordinary operation, including writes after the tag is assigned. The
    // only removable temporaries are single-use, inert constructor trees.
    pub(super) fn unit_result_plan(&mut self) -> Option<Plan> {
        let (ok, _) = result_parts(self.tcx(), self.local_ty(mir::RETURN_PLACE))?;
        if !ok.is_unit() || self.body.basic_blocks.len() > 220 {
            return None;
        }
        let mut uses = Uses::default();
        uses.visit_body(self.body);
        // The MIR visitor also counts the implicit read at each Return.
        // Any extra use (including a projection or a borrow) needs the
        // original representation.
        let mut writes = self
            .body
            .basic_blocks
            .iter()
            .filter(|bb| matches!(bb.terminator().kind, mir::TerminatorKind::Return))
            .count();
        let mut pending = Vec::new();
        for data in self.body.basic_blocks.iter() {
            for statement in &data.statements {
                if let mir::StatementKind::Assign(assign) = &statement.kind
                    && assign.0.as_local() == Some(mir::RETURN_PLACE)
                {
                    writes += 1;
                    self.unit_result_tag(&assign.1)?;
                    let mir::Rvalue::Aggregate(_, operands) = &assign.1 else {
                        return None;
                    };
                    for operand in operands {
                        if let Some(place) = operand.place() {
                            pending.push(place.as_local()?);
                        } else if !self.inert_debug_data(self.place_ty_of(operand), 0) {
                            return None;
                        }
                    }
                }
            }
        }
        if uses.0.get(&mir::RETURN_PLACE) != Some(&writes) {
            return None;
        }
        // One definition and one consumer per erased local. Constructor
        // arguments are checked transitively in the caller's MIR.
        let mut erased = HashSet::new();
        while let Some(local) = pending.pop() {
            if local.as_usize() <= self.body.arg_count
                || uses.0.get(&local) != Some(&2)
                || self.assignments(local) != 1
                || !erased.insert(local)
            {
                return None;
            }
            for data in self.body.basic_blocks.iter() {
                for statement in &data.statements {
                    if let mir::StatementKind::Assign(assign) = &statement.kind
                        && assign.0.as_local() == Some(local)
                    {
                        self.inert_init(local, &assign.1, &mut pending)?;
                    }
                }
                if let mir::TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(_),
                    ..
                } = &data.terminator().kind
                    && destination.as_local() == Some(local)
                {
                    let ty::FnDef(id, types) = *self.place_ty_of(func).kind() else {
                        return None;
                    };
                    if !self.tcx().is_mir_available(id)
                        || self.tcx().intrinsic(id).is_some()
                        || self.tcx().trait_of_assoc(id).is_some()
                        || self.tcx().fn_sig(id).skip_binder().safety().is_unsafe()
                    {
                        return None;
                    }
                    let body = self.tcx().optimized_mir(id);
                    let nested = MirInline::structured(self.lower, body, types.skip_binder());
                    nested.inert_constructor()?;
                    for arg in args {
                        pending.push(arg.node.place()?.as_local()?);
                    }
                }
            }
        }
        Some(Plan { erased })
    }

    fn inert_constructor(&self) -> Option<()> {
        let mut bb = mir::START_BLOCK;
        let mut visited = HashSet::new();
        while visited.insert(bb) {
            let data = &self.body.basic_blocks[bb];
            for statement in &data.statements {
                match &statement.kind {
                    mir::StatementKind::StorageLive(_)
                    | mir::StatementKind::StorageDead(_)
                    | mir::StatementKind::Nop => (),
                    mir::StatementKind::Assign(assign) => {
                        self.inert_init(assign.0.as_local()?, &assign.1, &mut Vec::new())?
                    }
                    _ => return None,
                }
            }
            match data.terminator().kind {
                mir::TerminatorKind::Return => return Some(()),
                mir::TerminatorKind::Goto { target } => bb = target,
                _ => return None,
            }
        }
        None
    }

    fn inert_init(
        &self,
        local: mir::Local,
        value: &mir::Rvalue<'tcx>,
        pending: &mut Vec<mir::Local>,
    ) -> Option<()> {
        let tcx = self.tcx();
        let ty = self.local_ty(local);
        let mir::Rvalue::Aggregate(kind, fields) = value else {
            return None;
        };
        let mir::AggregateKind::Adt(id, ..) = **kind else {
            return None;
        };
        if tcx.adt_def(id).has_dtor(tcx) {
            return None;
        }
        // unwrap formats Err through Debug. A custom formatter, just
        // like a user destructor, could have observable effects.
        if !tcx.is_lang_item(id, LangItem::Option) {
            let debug = tcx.get_diagnostic_item(sym::Debug)?;
            let method = tcx
                .associated_items(debug)
                .in_definition_order()
                .find(|item| item.name() == sym::fmt)?;
            let instance = ty::Instance::try_resolve(
                tcx,
                ty::TypingEnv::post_analysis(tcx, self.lower.id),
                method.def_id,
                tcx.mk_args(&[ty.into()]),
            )
            .ok()??;
            let imp = tcx.impl_of_assoc(instance.def_id())?;
            if !crate::program::builtin_derived_impl(tcx, imp, debug, sym::Debug) {
                return None;
            }
        }
        for field in fields {
            if let mir::Operand::Constant(c) = field {
                let ty = self.place_ty_of(field);
                if self.inert_debug_data(ty, 0) {
                    continue;
                }
                let def = ty.ty_adt_def()?;
                if !tcx.is_lang_item(def.did(), LangItem::Option) || ty.has_non_region_param() {
                    return None;
                }
                let value = self
                    .instantiate(c.const_)
                    .eval(
                        tcx,
                        ty::TypingEnv::post_analysis(tcx, self.lower.id),
                        c.span,
                    )
                    .ok()?;
                let variant = tcx
                    .try_destructure_mir_constant_for_user_output(value, ty)?
                    .variant?;
                if !tcx.is_lang_item(def.variant(variant).def_id, LangItem::OptionNone) {
                    return None;
                }
            } else {
                pending.push(field.place()?.as_local()?);
            }
        }
        Some(())
    }
}
