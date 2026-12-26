use rustc_middle::mir;
use rustc_middle::ty::{self, Ty, TyCtxt};
use rustc_span::def_id::DefId;

use crate::LangItem;

#[derive(Clone, Debug, PartialEq, Eq)]
enum Provenance {
    InputField(usize),
    RefInputField(usize),
    ClonedInputField(usize),
    ZeroSized,
    Aggregate(Vec<Provenance>),
    Unknown,
}

fn input_field(place: mir::Place<'_>) -> Option<usize> {
    if place.local != mir::Local::from_usize(1) {
        return None;
    }
    let mut elems = place.projection.iter();
    if !matches!(elems.next(), Some(mir::PlaceElem::Deref)) {
        return None;
    }
    let Some(mir::PlaceElem::Field(field, _)) = elems.next() else {
        return None;
    };
    if elems.next().is_some() {
        return None;
    }
    Some(field.as_usize())
}

fn is_zero_sized<'tcx>(tcx: TyCtxt<'tcx>, owner: DefId, value: Ty<'tcx>) -> bool {
    if value.is_unit() || matches!(value.kind(), ty::Adt(def, _) if def.is_phantom_data()) {
        return true;
    }
    let env = ty::TypingEnv::post_analysis(tcx, owner);
    tcx.layout_of(env.as_query_input(value))
        .is_ok_and(|layout| layout.size.bits() == 0)
}

fn is_clone_call<'tcx>(tcx: TyCtxt<'tcx>, id: DefId) -> bool {
    if tcx.item_name(id).as_str() != "clone" {
        return false;
    }
    tcx.trait_of_assoc(id)
        .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Clone))
        || tcx.impl_of_assoc(id).is_some_and(|imp| {
            tcx.impl_opt_trait_ref(imp).is_some_and(|tref| {
                tcx.is_lang_item(tref.skip_binder().def_id, LangItem::Clone)
            })
        })
}

struct Proof<'tcx> {
    tcx: TyCtxt<'tcx>,
    owner: DefId,
}

impl<'tcx> Proof<'tcx> {
    fn operand(&self, operand: &mir::Operand<'tcx>, values: &[Provenance]) -> Provenance {
        match operand {
            mir::Operand::Move(place) | mir::Operand::Copy(place) => {
                if place.projection.is_empty() {
                    values
                        .get(place.local.as_usize())
                        .cloned()
                        .unwrap_or(Provenance::Unknown)
                } else if let Some(field) = input_field(*place) {
                    Provenance::InputField(field)
                } else {
                    Provenance::Unknown
                }
            }
            mir::Operand::Constant(value) => {
                if is_zero_sized(self.tcx, self.owner, value.ty()) {
                    Provenance::ZeroSized
                } else {
                    Provenance::Unknown
                }
            }
            mir::Operand::RuntimeChecks(_) => Provenance::Unknown,
        }
    }

    fn rvalue(&self, rvalue: &mir::Rvalue<'tcx>, values: &[Provenance]) -> Provenance {
        match rvalue {
            mir::Rvalue::Use(operand, _) => self.operand(operand, values),
            mir::Rvalue::Ref(_, mir::BorrowKind::Shared, place) => {
                if let Some(field) = input_field(*place) {
                    Provenance::RefInputField(field)
                } else {
                    Provenance::Unknown
                }
            }
            mir::Rvalue::Aggregate(boxed, operands) => {
                if matches!(&**boxed, mir::AggregateKind::Adt(..) | mir::AggregateKind::Tuple) {
                    Provenance::Aggregate(
                        operands
                            .iter()
                            .map(|operand| self.operand(operand, values))
                            .collect(),
                    )
                } else {
                    Provenance::Unknown
                }
            }
            _ => Provenance::Unknown,
        }
    }
}

// Prove that a Clone::clone body only reconstructs Self from the matching
// fields of its input. This is a data-flow proof over optimized MIR, not a
// name or source-shape match: unknown calls, writes, casts, or computed field
// values all make the proof fail conservatively.
pub(super) fn external_structural_clone_body<'tcx>(tcx: TyCtxt<'tcx>, owner: DefId) -> bool {
    if owner.is_local() || !tcx.is_mir_available(owner) {
        return false;
    }
    let body = tcx.optimized_mir(owner);
    if body.arg_count != 1 || body.basic_blocks.len() > 64 {
        return false;
    }
    let proof = Proof { tcx, owner };
    let mut values = vec![Provenance::Unknown; body.local_decls.len()];
    let mut block = mir::BasicBlock::ZERO;
    let mut returned = false;
    for _ in 0..body.basic_blocks.len() + 1 {
        let Some(data) = body.basic_blocks.get(block) else {
            return false;
        };
        for statement in &data.statements {
            match &statement.kind {
                mir::StatementKind::StorageLive(_)
                | mir::StatementKind::StorageDead(_)
                | mir::StatementKind::Nop => {}
                mir::StatementKind::Assign(assign) => {
                    let (dest, rvalue) = &**assign;
                    if !dest.projection.is_empty() {
                        return false;
                    }
                    let value = proof.rvalue(rvalue, &values);
                    if value == Provenance::Unknown {
                        return false;
                    }
                    values[dest.local.as_usize()] = value;
                }
                _ => return false,
            }
        }
        match &data.terminator().kind {
            mir::TerminatorKind::Goto { target } => block = *target,
            mir::TerminatorKind::Return => {
                returned = true;
                break;
            }
            mir::TerminatorKind::Call {
                func,
                args,
                destination,
                target: Some(target),
                ..
            } => {
                let func_ty = func.ty(&body.local_decls, tcx);
                let ty::FnDef(id, _) = *func_ty.kind() else {
                    return false;
                };
                if !is_clone_call(tcx, id) || args.len() != 1 || !destination.projection.is_empty()
                {
                    return false;
                }
                let source = proof.operand(&args[0].node, &values);
                let (Provenance::RefInputField(field) | Provenance::InputField(field)) = source
                else {
                    return false;
                };
                values[destination.local.as_usize()] = Provenance::ClonedInputField(field);
                block = *target;
            }
            mir::TerminatorKind::FalseEdge { real_target, .. }
            | mir::TerminatorKind::FalseUnwind { real_target, .. } => block = *real_target,
            _ => return false,
        }
    }
    if !returned {
        return false;
    }
    let Provenance::Aggregate(fields) = &values[mir::RETURN_PLACE.as_usize()] else {
        return false;
    };
    let self_ty = body.local_decls[mir::RETURN_PLACE].ty;
    let ty::Adt(def, args) = self_ty.kind() else {
        return false;
    };
    if !def.is_struct() || fields.len() != def.non_enum_variant().fields.len() {
        return false;
    }
    def.non_enum_variant()
        .fields
        .iter()
        .enumerate()
        .all(|(index, field)| {
            let field_ty = tcx
                .type_of(field.did)
                .instantiate(tcx, args)
                .skip_normalization();
            if is_zero_sized(tcx, owner, field_ty)
                && matches!(fields.get(index), Some(Provenance::ZeroSized))
                && (field_ty.is_unit()
                    || matches!(field_ty.kind(), ty::Adt(def, _) if def.is_phantom_data()))
            {
                return true;
            }
            matches!(
                fields.get(index),
                Some(Provenance::InputField(source) | Provenance::ClonedInputField(source))
                    if *source == index
            )
        })
}
