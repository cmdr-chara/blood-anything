// A scalar state machine wrapped around a borrowed chunk cursor. Follow
// every normal path through next, including checks and writes before the
// poll. Only the tuple construction inside Option::map may follow it.
use super::*;

type Env<'tcx> = HashMap<mir::Local, MirValue<'tcx>>;

impl<'a, 'b, 'tcx> MirInline<'a, 'b, 'tcx> {
    pub(super) fn state_factory(
        &mut self,
        input: MirValue<'tcx>,
        setup: &mut Vec<String>,
        nested: Ty<'tcx>,
        cursor: Ty<'tcx>,
    ) -> Result<(MirValue<'tcx>, Vec<MirValue<'tcx>>), String> {
        let first = mir::Local::from_usize(1);
        let mut env = HashMap::from([(first, input)]);
        let mut inner = None;
        let mut fields = Vec::new();
        let mut storage = None;
        for step in self.steps()? {
            match step {
                Step::Call(local, id, args, operands)
                    if inner.is_none()
                        && self.local_ty(local) == nested
                        && matches!(operands.as_slice(), [arg] if direct_local(arg) == Some(first)) =>
                {
                    let (target, site) = self.lower.resolved(id, args);
                    let mut factory = MirInline::chunk_body(self.lower, target, site, 1)?;
                    storage = Some(factory.chunk_source(env[&first].clone(), setup, cursor)?);
                    inner = Some(local);
                }
                Step::Assign(local, rv @ Rvalue::Use(..))
                    if self.local_ty(local) == self.tcx().types.u32 =>
                {
                    let value = self.eval_rvalue(rv, self.local_ty(local), &env)?;
                    let name = self.lower.chunk_local("baInitial");
                    setup.push(format!("let {name}: u32 = {}", value.text));
                    env.insert(local, self.value(name, value.ty));
                }
                Step::Assign(mir::RETURN_PLACE, Rvalue::Aggregate(kind, args))
                    if matches!(**kind, mir::AggregateKind::Adt(..))
                        && args
                            .raw
                            .first()
                            .and_then(direct_local)
                            .is_some_and(|l| Some(l) == inner) =>
                {
                    fields.push(self.value(String::new(), nested));
                    for arg in args.iter().skip(1) {
                        let value = self.eval_operand(arg, &env)?;
                        if value.ty != self.tcx().types.u32 {
                            return Err("non-scalar cursor state".into());
                        }
                        let name = self
                            .lower
                            .chunk_local(&format!("baCoordinate{}", fields.len()));
                        setup.push(format!("let {name}: u32 = {}", value.text));
                        fields.push(self.value(name, value.ty));
                    }
                }
                _ => return Err("unproven cursor constructor".into()),
            }
        }
        if fields.is_empty() {
            return Err("missing cursor state".into());
        }
        Ok((storage.ok_or("missing inner cursor")?, fields))
    }

    // Evaluate captures using their MIR projections. Only accept a pure
    // tuple of two u32s and the exact forwarded item. No callback is run
    // at exhaustion, so the coordinates alone can be bound before polling.
    fn coordinates(&mut self, captures: Vec<MirValue<'tcx>>) -> Code {
        let closure = mir::Local::from_usize(1);
        let item = mir::Local::from_usize(2);
        if self.body.arg_count != 2
            || !matches!(
                self.local_ty(item).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        {
            return Err("cursor mapping type".into());
        }
        let mut env = HashMap::from([(
            closure,
            MirValue {
                text: String::new(),
                ty: self.local_ty(closure),
                shape: MirShape::Tuple(captures),
            },
        )]);
        let mut pair = None;
        for step in self.steps()? {
            match step {
                Step::Assign(local, rv @ Rvalue::Use(..))
                    if self.local_ty(local).peel_refs() == self.tcx().types.u32 =>
                {
                    let value = self.eval_rvalue(rv, self.local_ty(local), &env)?;
                    env.insert(local, value);
                }
                Step::Assign(mir::RETURN_PLACE, Rvalue::Aggregate(kind, args))
                    if matches!(**kind, mir::AggregateKind::Tuple) =>
                {
                    let [first, second, last] = args.raw.as_slice() else {
                        return Err("cursor tuple arity".into());
                    };
                    let x = self.eval_operand(first, &env)?;
                    let y = self.eval_operand(second, &env)?;
                    if x.ty != self.tcx().types.u32
                        || x.ty != y.ty
                        || direct_local(last) != Some(item)
                    {
                        return Err("cursor tuple fields".into());
                    }
                    pair = Some(format!("({}, {})", x.text, y.text));
                }
                _ => return Err("effectful cursor mapping".into()),
            }
        }
        pair.ok_or("missing cursor tuple".into())
    }

    pub(super) fn state_step(&mut self, fields: Vec<MirValue<'tcx>>) -> Code {
        let receiver = mir::Local::from_usize(1);
        let env = HashMap::from([(
            receiver,
            MirValue {
                text: String::new(),
                ty: self.local_ty(receiver),
                shape: MirShape::Tuple(fields),
            },
        )]);
        self.state_path(mir::START_BLOCK, env, &mut 64)
    }

    fn state_path(
        &mut self,
        mut block: mir::BasicBlock,
        mut env: Env<'tcx>,
        budget: &mut usize,
    ) -> Code {
        let tcx = self.tcx();
        let receiver = mir::Local::from_usize(1);
        let mut borrow = None;
        let mut poll = None;
        let mut mapper = None;
        let mut result = None;
        let mut lines = Vec::new();
        while *budget > 0 {
            *budget -= 1;
            let bb = &self.body.basic_blocks[block];
            for statement in &bb.statements {
                let (dest, rv) = match &statement.kind {
                    StatementKind::Nop
                    | StatementKind::StorageLive(_)
                    | StatementKind::StorageDead(_) => continue,
                    StatementKind::Assign(pair) => &**pair,
                    _ => return Err("cursor state statement".into()),
                };
                if let [PlaceElem::Deref, PlaceElem::Field(field, _)] = dest.projection.as_slice()
                    && dest.local == receiver
                    && field.as_usize() != 0
                    && poll.is_none()
                    && matches!(rv, Rvalue::Use(..))
                {
                    let target = self.eval_place(*dest, &env)?;
                    let value = self.eval_rvalue(rv, target.ty, &env)?;
                    lines.push(format!("{} = {}", target.text, value.text));
                    continue;
                }
                let local = dest.as_local().ok_or("indirect cursor write")?;
                if self.assignments(local) != 1 {
                    return Err("reassigned cursor temporary".into());
                }
                let ty = self.local_ty(local);
                match rv {
                    Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place)
                        if place.local == receiver
                            && borrow.is_none()
                            && poll.is_none()
                            && matches!(place.projection.as_slice(), [PlaceElem::Deref, PlaceElem::Field(field, _)] if field.as_usize() == 0) =>
                    {
                        borrow = Some((local, self.place_ty(*place)));
                    }
                    Rvalue::Use(..)
                    | Rvalue::Aggregate(..)
                    | Rvalue::BinaryOp(
                        mir::BinOp::Ge
                        | mir::BinOp::Lt
                        | mir::BinOp::AddWithOverflow
                        | mir::BinOp::Add,
                        _,
                    ) if poll.is_none()
                        && (ty == tcx.types.bool
                            || ty == tcx.types.u32
                            || matches!(ty.kind(), ty::Tuple(types) if types.iter().all(|t| t == tcx.types.u32 || t == tcx.types.bool))) =>
                    {
                        let value = self.eval_rvalue(rv, ty, &env)?;
                        let name = self
                            .lower
                            .chunk_local(&format!("baState{}", local.as_usize()));
                        lines.push(format!("let {name} = {}", value.text));
                        env.insert(local, self.value(name, ty));
                    }
                    Rvalue::Ref(_, mir::BorrowKind::Shared, place)
                        if self.place_ty(*place) == tcx.types.u32 && place.as_local().is_some() =>
                    {
                        let value = self.eval_rvalue(rv, ty, &env)?;
                        env.insert(local, value);
                    }
                    Rvalue::Aggregate(kind, args)
                        if poll.is_some()
                            && mapper.is_none()
                            && matches!(**kind, mir::AggregateKind::Closure(..)) =>
                    {
                        let ty::Closure(id, site) = *ty.kind() else {
                            return Err("cursor map type".into());
                        };
                        let captures = args
                            .iter()
                            .map(|arg| self.eval_operand(arg, &env))
                            .collect::<Result<Vec<_>, _>>()?;
                        if !captures.iter().all(|v| v.ty.peel_refs() == tcx.types.u32) {
                            return Err("cursor capture".into());
                        }
                        mapper = Some((local, id, site, captures));
                    }
                    _ => return Err("unproven cursor update".into()),
                }
            }
            block = match &bb.terminator().kind {
                TerminatorKind::Goto { target } => *target,
                TerminatorKind::Assert {
                    cond,
                    expected,
                    target,
                    ..
                } if poll.is_none() => {
                    let condition = self.eval_operand(cond, &env)?;
                    lines.push(format!("assert ({}) == {expected}", condition.text));
                    *target
                }
                TerminatorKind::SwitchInt { discr, targets }
                    if borrow.is_none() && poll.is_none() =>
                {
                    let condition = self.eval_operand(discr, &env)?;
                    if condition.ty != tcx.types.bool {
                        return Err("cursor condition".into());
                    }
                    let yes = self.state_path(targets.target_for_value(1), env.clone(), budget)?;
                    let no = self.state_path(targets.target_for_value(0), env, budget)?;
                    lines.push(format!("if {} {yes} else {no}", condition.text));
                    return Ok(super::block(&lines));
                }
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(target),
                    ..
                } => {
                    let ty::FnDef(id, site) = *self.place_ty_of(func).kind() else {
                        return Err("cursor call".into());
                    };
                    if let [input] = args.as_ref()
                        && let Some((borrowed, nested)) = borrow
                        && poll.is_none()
                        && tcx.is_lang_item(id, LangItem::IteratorNext)
                        && site.skip_binder().type_at(0) == nested
                        && direct_local(&input.node) == Some(borrowed)
                    {
                        poll = Some(destination.as_local().ok_or("cursor poll destination")?);
                    } else if let [input, callback] = args.as_ref()
                        && let Some((local, id_map, types, captures)) = mapper.take()
                        && destination.as_local() == Some(mir::RETURN_PLACE)
                        && result.is_none()
                        && direct_local(&callback.node) == Some(local)
                        && direct_local(&input.node).is_some_and(|l| Some(l) == poll)
                        && self
                            .place_ty_of(&input.node)
                            .ty_adt_def()
                            .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::Option))
                        && tcx.crate_name(id.krate).as_str() == "core"
                        && tcx.trait_of_assoc(id).is_none()
                        && tcx.item_name(id).as_str() == "map"
                    {
                        let mut body = MirInline::chunk_body(self.lower, id_map, types, 1)?;
                        result = Some(body.coordinates(captures)?);
                    } else {
                        return Err("unexpected cursor call".into());
                    }
                    *target
                }
                TerminatorKind::Return => {
                    lines.push(result.ok_or("incomplete cursor poll")?);
                    return Ok(super::block(&lines));
                }
                _ => return Err("cursor state control flow".into()),
            };
        }
        Err("cursor path budget".into())
    }
}
