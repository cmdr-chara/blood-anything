// Keep exclusive chunk loans local to the machine that initializes an owner.
// Only the offset, extent and presence flag cross dispatch blocks at runtime.
// Unknown consumers cannot read erased locals from the normal value table.
use super::*;

#[derive(Clone)]
struct Span<'tcx> {
    base: String,
    at: String,
    end: String,
    width: String,
    conversion: Conversion<'tcx>,
}

#[derive(Default)]
pub(in crate::lower::mir_inline) struct Fill<'tcx> {
    spans: HashMap<mir::Local, Span<'tcx>>,
    items: HashMap<mir::Local, (String, MirValue<'tcx>)>,
}

impl<'tcx> Fill<'tcx> {
    pub(in crate::lower::mir_inline) fn assign(
        &mut self,
        machine: &mut MirInline<'_, '_, 'tcx>,
        dest: mir::Place<'tcx>,
        rv: &Rvalue<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        if self.spans.is_empty() || !dest.projection.is_empty() {
            return Ok(false);
        }
        let local = dest.local;
        if let Rvalue::Discriminant(p) = rv
            && p.projection.is_empty()
            && let Some((present, _)) = self.items.get(&p.local)
        {
            let slot = env.get(&local).ok_or("fill discriminant")?;
            lines.push(format!("{} = if {present} {{ 1 }} else {{ 0 }}", slot.text));
            return Ok(true);
        }
        if local == mir::RETURN_PLACE || machine.assignments(local) != 1 || env.contains_key(&local)
        {
            return Ok(false);
        }
        match rv {
            Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
            | Rvalue::Use(Operand::Move(place), _)
                if place.projection.is_empty() =>
            {
                let Some(span) = self.spans.get(&place.local) else {
                    return Ok(false);
                };
                self.spans.insert(local, span.clone());
            }
            Rvalue::Use(Operand::Copy(p) | Operand::Move(p), _)
                if matches!(p.projection.as_slice(), [PlaceElem::Downcast(_, v), PlaceElem::Field(i, _)]
                    if v.as_usize() == 1 && i.as_usize() == 0) =>
            {
                let Some((present, item)) = self.items.get(&p.local) else {
                    return Ok(false);
                };
                if machine.local_ty(local) != item.ty || !write_only(machine.body, local) {
                    return Err("fill item type".into());
                }
                lines.push(format!("assert {present}"));
                machine
                    .aliases
                    .borrow_mut()
                    .insert(local, item.text.clone());
                machine
                    .alias_shapes
                    .borrow_mut()
                    .insert(local, item.shape.clone());
            }
            _ => return Ok(false),
        }
        Ok(true)
    }

    pub(in crate::lower::mir_inline) fn call(
        &mut self,
        machine: &mut MirInline<'_, '_, 'tcx>,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        input: mir::Local,
        dest: mir::Local,
        env: &mut HashMap<mir::Local, MirValue<'tcx>>,
        declarations: &mut Vec<String>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        if dest == mir::RETURN_PLACE || machine.assignments(dest) != 1 {
            return Ok(false);
        }
        let tcx = machine.tcx();
        let ty = machine.local_ty(dest);
        let source = machine.local_ty(input);
        let stem = format!("baFill{}x{}", machine.depth, dest.as_usize());
        if let Some(span) = self.spans.get(&input) {
            if tcx.is_lang_item(id, LangItem::IntoIterIntoIter) && source == ty {
                self.spans.insert(dest, span.clone());
                return Ok(true);
            }
            let Span {
                base,
                at,
                end,
                width,
                conversion,
            } = span;
            if !tcx.is_lang_item(id, LangItem::IteratorNext)
                || !matches!(ty.kind(), ty::Adt(d, a) if tcx.is_lang_item(d.did(), LangItem::Option)
                    && a.type_at(0) == conversion.output)
            {
                return Err("unsupported fill consumer".into());
            }
            env.remove(&dest);
            let present = format!("{stem}Has");
            let start = format!("{stem}Lo");
            let limit = format!("{stem}Hi");
            declarations.push(format!("let {present}: bool = false"));
            declarations.push(format!("let {start}: u64 = 0u64"));
            declarations.push(format!("let {limit}: u64 = 0u64"));
            lines.push(format!("{present} = {width} <= ({end} - {at})"));
            let element = conversion.element;
            let slice = Ty::new_slice(tcx, element);
            let input = MirValue {
                text: base.clone(),
                ty: Ty::new_mut_ref(tcx, tcx.lifetimes.re_erased, slice),
                shape: MirShape::MutSliceAddress {
                    element,
                    start: start.clone(),
                    end: limit.clone(),
                    projection: None,
                    align: machine.mutable_element_alignment(element)?,
                    setup: None,
                },
            };
            let mut item = machine.machine_call(
                conversion.method,
                conversion.site,
                vec![input],
                conversion.output,
            )?;
            let MirShape::MutSliceAddress { setup, .. } = &mut item.shape else {
                return Err("unproven mutable fill conversion".into());
            };
            let prepare = setup.take().unwrap_or_default();
            lines.push(format!(
                "if {present} {{
                {start} = {at}
                {at} = {at} + {width}
                {limit} = {at}
                {prepare}
            }}"
            ));
            self.items.insert(dest, (present, item));
            return Ok(true);
        }
        let ty::Adt(def, parameters) = *ty.kind() else {
            return Ok(false);
        };
        if env.contains_key(&dest)
            || !matches!(source.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
            if *inner == machine.local_ty(mir::RETURN_PLACE))
            || !def.is_struct()
            || def.non_enum_variant().fields.len() != 1
            || ty.needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, machine.lower.id))
            || !matches!(
                machine.alias_shapes.borrow().get(&input),
                Some(MirShape::MutablePlace)
            )
        {
            return Ok(false);
        }
        let owner = machine
            .aliases
            .borrow()
            .get(&input)
            .cloned()
            .ok_or("fill owner")?;
        let cursor = machine.normalize_ty(
            def.non_enum_variant().fields[rustc_abi::FieldIdx::ZERO]
                .ty(tcx, parameters)
                .skip_normalization(),
        );
        let (method, site) = machine.lower.resolved(id, args);
        if track_caller(tcx, method) || track_caller(tcx, id) {
            return Err("tracked fill factory".into());
        }
        let mut factory = MirInline::chunk_body(machine.lower, method, site, 0)?;
        let receiver = MirValue {
            ty: source,
            text: owner,
            shape: MirShape::MutablePlace,
        };
        let value = factory.chunk_source(receiver, lines, cursor)?;
        let MirShape::Tuple(parts) = value.shape else {
            return Err("fill factory".into());
        };
        let [base, _] = parts.as_slice() else {
            return Err("fill length".into());
        };
        let MirShape::MutSliceAddress {
            start,
            end: stop,
            element,
            setup: None,
            projection: None,
            ..
        } = &base.shape
        else {
            return Err("fill provenance".into());
        };
        let next = tcx
            .lang_items()
            .get(LangItem::IteratorNext)
            .ok_or("iterator next")?;
        let (method, site) = machine.lower.resolved(next, tcx.mk_args(&[ty.into()]));
        if track_caller(tcx, method) {
            return Err("tracked fill iterator".into());
        }
        let mut next = MirInline::chunk_body(machine.lower, method, site, 0)?;
        let conversion = next.chunk_mapping(cursor)?;
        let (project, _) = machine.lower.resolved(conversion.method, conversion.site);
        if track_caller(tcx, project) || track_caller(tcx, conversion.method) {
            return Err("tracked fill projection".into());
        }
        if conversion.element != *element {
            return Err("fill element type".into());
        }
        let at = format!("{stem}At");
        let end = format!("{stem}End");
        let width = format!("{stem}Width");
        for (slot, expr) in [(&at, start), (&end, stop), (&width, &value.text)] {
            declarations.push(format!("let {slot}: u64 = 0u64"));
            lines.push(format!("{slot} = {expr}"));
        }
        self.spans.insert(
            dest,
            Span {
                base: base.text.clone(),
                at,
                end,
                width,
                conversion,
            },
        );
        Ok(true)
    }
}

// The loan points into the current chunk only. Never let a previous
// iteration's bounds survive through a copied reference or a reborrow.
fn write_only<'tcx>(body: &mir::Body<'tcx>, local: mir::Local) -> bool {
    use mir::visit::{MutatingUseContext, PlaceContext, Visitor};
    struct Writes {
        local: mir::Local,
        valid: bool,
    }
    impl<'tcx> Visitor<'tcx> for Writes {
        fn visit_place(
            &mut self,
            place: &mir::Place<'tcx>,
            context: PlaceContext,
            _: mir::Location,
        ) {
            if place.local == self.local && context.is_use() {
                self.valid &= matches!(
                    context,
                    PlaceContext::MutatingUse(MutatingUseContext::Store)
                ) && matches!(place.projection.as_slice(), [] | [PlaceElem::Deref]);
            }
        }
    }
    let mut writes = Writes { local, valid: true };
    writes.visit_body(body);
    writes.valid
}
