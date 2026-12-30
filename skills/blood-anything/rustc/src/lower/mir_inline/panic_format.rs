//! Check that building a panic payload and formatting its arguments can be
//! replaced by the machine's normal panic trap. Keep effects preceding the
//! first formatted argument and follow only fresh formatting temporaries.
use super::*;
use mir::{Operand, Rvalue, StatementKind, TerminatorKind};

impl<'tcx> MirInline<'_, '_, 'tcx> {
    pub(super) fn format_temporary(&self, statement: &mir::Statement<'tcx>) -> bool {
        match &statement.kind {
            StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {
                true
            }
            StatementKind::Assign(assign) if assign.0.as_local().is_some() => match &assign.1 {
                Rvalue::Use(Operand::Constant(_) | Operand::Copy(_), _) => {
                    self.place_ty(assign.0).is_ref()
                }
                Rvalue::Aggregate(kind, ops) => {
                    matches!(**kind, mir::AggregateKind::Tuple)
                        && ops.iter().all(|op| self.place_ty_of(op).is_ref())
                }
                _ => false,
            },
            _ => false,
        }
    }

    pub(super) fn formatted_panic(&self, bb: mir::BasicBlock) -> bool {
        let TerminatorKind::Call { destination, .. } =
            &self.body.basic_blocks[bb].terminator().kind
        else {
            return false;
        };
        self.place_ty(*destination)
            .ty_adt_def()
            .is_some_and(|d| self.tcx().is_lang_item(d.did(), LangItem::FormatArgument))
            && self.pure_format_path(self.body, bb, true).is_some()
    }

    pub(super) fn inert_debug_data(&self, ty: Ty<'tcx>, depth: usize) -> bool {
        if depth > 8 {
            return false;
        }
        match ty.kind() {
            _ if ty.is_numeric() || ty.is_bool() || ty.is_char() => true,
            ty::Tuple(fields) if fields.is_empty() => true,
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.inert_debug_data(field, depth + 1)),
            ty::Ref(_, inner, hir::Mutability::Not) => self.inert_debug_data(*inner, depth + 1),
            _ => false,
        }
    }

    // Building a format argument only stores a function pointer; the panic
    // entry calls it later, so a user implementation must be proven pure here.
    pub(super) fn inert_format_argument(&self, func: Ty<'tcx>) -> bool {
        let tcx = self.tcx();
        let ty::FnDef(id, args) = *func.kind() else { return false };
        let args = args.skip_binder();
        let output = tcx.fn_sig(id).instantiate(tcx, args).skip_normalization().skip_binder().output();
        if !output
            .ty_adt_def()
            .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::FormatArgument))
        {
            return true;
        }
        args.types().all(|ty| {
            let inner = ty.peel_refs();
            inner.is_primitive()
                || inner.is_str()
                || inner
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
                || tcx.item_name(id).as_str() == "new_debug"
                    && (self.inert_debug(ty).is_some()
                        || crate::program::inert_debug_format(tcx, self.lower.id, inner).is_some())
        })
    }

    fn inert_debug(&self, ty: Ty<'tcx>) -> Option<()> {
        // The core Debug implementations for scalars and tuples only write
        // their representation to the formatter. They cannot mutate outside
        // state, so replacing the unreachable panic payload by a trap cannot
        // drop an observable effect. User implementations are still inspected
        // through MIR below.
        if self.inert_debug_data(ty, 0) {
            return Some(());
        }
        let tcx = self.tcx();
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
        if !tcx.is_mir_available(instance.def_id()) || !instance.args.is_empty() {
            return None;
        }
        let body = tcx.optimized_mir(instance.def_id());
        self.pure_format_path(body, mir::START_BLOCK, false)
    }

    fn pure_format_path(
        &self,
        body: &mir::Body<'tcx>,
        start: mir::BasicBlock,
        panic: bool,
    ) -> Option<()> {
        let tcx = self.tcx();
        let core = tcx.lang_items().clone_fn()?.krate;
        let mut constructed = HashSet::new();
        let mut templates = HashSet::new();
        let mut visited = HashSet::new();
        let mut bb = start;
        while visited.insert(bb) {
            let data = &body.basic_blocks[bb];
            let local = |op: &Operand<'tcx>| op.place()?.as_local();
            if !panic || bb != start {
                for statement in &data.statements {
                    match &statement.kind {
                        StatementKind::StorageLive(_)
                        | StatementKind::StorageDead(_)
                        | StatementKind::Nop => {}
                        StatementKind::Assign(assign) => {
                            let (place, value) = &**assign;
                            let dest = place.as_local()?;
                            if constructed.contains(&dest) || templates.contains(&dest) {
                                return None;
                            }
                            match value {
                                Rvalue::Use(Operand::Constant(_), _) => {
                                    templates.insert(dest);
                                }
                                Rvalue::Use(Operand::Copy(_), _)
                                    if body.local_decls[dest].ty.is_ref() => {}
                                Rvalue::Aggregate(kind, ops)
                                    if matches!(**kind, mir::AggregateKind::Tuple)
                                        && ops
                                            .iter()
                                            .all(|op| op.ty(&body.local_decls, tcx).is_ref()) => {}
                                Rvalue::Aggregate(kind, ops)
                                    if matches!(**kind, mir::AggregateKind::Array(_))
                                        && ops.iter().all(|op| {
                                            local(op).is_some_and(|l| constructed.contains(&l))
                                        }) =>
                                {
                                    constructed.insert(dest);
                                }
                                Rvalue::Ref(_, mir::BorrowKind::Shared, source)
                                    if source
                                        .as_local()
                                        .is_some_and(|l| constructed.contains(&l)) =>
                                {
                                    constructed.insert(dest);
                                }
                                Rvalue::Ref(_, mir::BorrowKind::Shared, _) if !panic => {}
                                _ => return None,
                            }
                        }
                        _ => return None,
                    }
                }
            }
            let TerminatorKind::Call {
                func,
                args,
                destination,
                target,
                unwind: mir::UnwindAction::Continue,
                ..
            } = &data.terminator().kind
            else {
                return None;
            };
            let ty::FnDef(id, _) = *func.ty(&body.local_decls, tcx).kind() else {
                return None;
            };
            if id.krate != core {
                return None;
            }
            let dest = destination.as_local()?;
            let output = body.local_decls[dest].ty.ty_adt_def().map(|d| d.did());
            if panic
                && target.is_none()
                && tcx.is_lang_item(id, LangItem::PanicFmt)
                && args.len() == 1
                && constructed.contains(&local(&args[0].node)?)
            {
                return Some(());
            }
            let next = (*target)?;
            if !panic
                && tcx.item_name(id).as_str() == "write_fmt"
                && tcx.def_path_str(id).contains("fmt::Formatter")
                && dest == mir::RETURN_PLACE
                && self.tail_returns(body, next)
                && args.len() == 2
                && local(&args[0].node)? == mir::Local::from_usize(2)
                && constructed.contains(&local(&args[1].node)?)
            {
                return Some(());
            }
            if output.is_some_and(|d| tcx.is_lang_item(d, LangItem::FormatArgument))
                && args.len() == 1
            {
                let mut arg = args[0].node.ty(&body.local_decls, tcx);
                if panic {
                    arg = self.instantiate_ty(arg);
                }
                let ty::Ref(_, value, hir::Mutability::Not) = *arg.kind() else {
                    return None;
                };
                match tcx.item_name(id).as_str() {
                    "new_display" if value.is_integral() => {}
                    "new_debug" if panic => self.inert_debug(value)?,
                    _ => return None,
                }
            } else if !output.is_some_and(|d| tcx.is_lang_item(d, LangItem::FormatArguments))
                || tcx.item_name(id).as_str() != "new"
                || args.len() != 2
                || !(matches!(args[0].node, Operand::Constant(_))
                    || local(&args[0].node).is_some_and(|l| templates.contains(&l)))
                || !constructed.contains(&local(&args[1].node)?)
            {
                return None;
            }
            if !constructed.insert(dest) {
                return None;
            }
            bb = next;
        }
        None
    }
}
