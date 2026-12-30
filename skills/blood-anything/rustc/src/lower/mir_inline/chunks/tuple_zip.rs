// Prove an external tuple iterator's behavior from its instantiated MIR.
// The only opaque operations here are IntoIterator on slice references and
// Iterator::next on the resulting standard slice iterators.
use super::*;

#[derive(Clone, PartialEq)]
enum Value {
    Slice(usize),
    Cursor(usize),
    Item(usize),
    Fields(Vec<Value>),
    Option(Option<Box<Value>>),
    Tag(u128),
}

type Locals = HashMap<mir::Local, Value>;

fn read(place: mir::Place<'_>, env: &Locals) -> Option<Value> {
    let mut value = env.get(&place.local)?;
    for step in place.projection {
        value = match (step, value) {
            (PlaceElem::Deref, _) => value,
            (PlaceElem::Field(field, _), Value::Fields(fields)) => fields.get(field.as_usize())?,
            (PlaceElem::Downcast(_, variant), Value::Option(Some(_)))
                if variant.as_usize() == 1 =>
            {
                value
            }
            (PlaceElem::Field(field, _), Value::Option(Some(item))) if field.as_usize() == 0 => {
                item
            }
            _ => return None,
        };
    }
    Some(value.clone())
}

impl<'tcx> MirInline<'_, '_, 'tcx> {
    fn zip_value(&self, rv: &Rvalue<'tcx>, env: &Locals) -> Option<Value> {
        match rv {
            Rvalue::Use(operand, _) => read(operand.place()?, env),
            Rvalue::Ref(_, mir::BorrowKind::Mut { .. }, place) => read(*place, env),
            Rvalue::Discriminant(place) => {
                let Value::Option(payload) = read(*place, env)? else {
                    return None;
                };
                Some(Value::Tag(payload.is_some() as u128))
            }
            Rvalue::Aggregate(kind, operands) => {
                let mut fields = operands
                    .iter()
                    .map(|arg| read(arg.place()?, env))
                    .collect::<Option<Vec<_>>>()?;
                match &**kind {
                    mir::AggregateKind::Tuple => Some(Value::Fields(fields)),
                    mir::AggregateKind::Adt(id, variant, ..)
                        if self.tcx().is_lang_item(*id, LangItem::Option) =>
                    {
                        match variant.as_usize() {
                            0 => Some(Value::Option(None)),
                            1 => Some(Value::Option(Some(Box::new(fields.pop()?)))),
                            _ => None,
                        }
                    }
                    mir::AggregateKind::Adt(id, ..) if self.tcx().adt_def(*id).is_struct() => {
                        Some(Value::Fields(fields))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    fn zip_factory(&mut self, input: Value) -> Option<Value> {
        let tcx = self.tcx();
        if self.body.arg_count != 1 {
            return None;
        }
        let mut env = Locals::from([(mir::Local::from_usize(1), input)]);
        for step in self.linear_steps(false).ok()? {
            let (dest, value) = match step {
                // Compiler-generated drop flags have no consumer on a straight-line path.
                Step::Assign(dest, Rvalue::Use(Operand::Constant(_), _))
                    if self.local_ty(dest).is_bool() =>
                {
                    env.remove(&dest);
                    continue;
                }
                Step::Assign(dest, rv) => (dest, self.zip_value(rv, &env)?),
                Step::Call(dest, id, site, args) => {
                    let [arg] = args.as_slice() else { return None };
                    let input = read(arg.place()?, &env)?;
                    let result = if tcx.is_lang_item(id, LangItem::IntoIterIntoIter) {
                        let Value::Slice(i) = input else { return None };
                        if !matches!(self.place_ty_of(arg).kind(), ty::Ref(_, t, _) if t.is_slice())
                        {
                            return None;
                        }
                        Value::Cursor(i)
                    } else {
                        let (method, site) = self.lower.resolved(id, site);
                        if track_caller(tcx, id) || track_caller(tcx, method) {
                            return None;
                        }
                        MirInline::chunk_body(self.lower, method, site, self.depth + 1)
                            .ok()?
                            .zip_factory(input)?
                    };
                    (dest, result)
                }
            };
            if self
                .local_ty(dest)
                .needs_drop(tcx, ty::TypingEnv::post_analysis(tcx, self.lower.id))
            {
                return None;
            }
            env.insert(dest, value);
        }
        env.remove(&mir::RETURN_PLACE)
    }

    // For each possible first exhausted input, follow the actual branch
    // decisions. All earlier pulls must succeed in order and later lanes
    // must remain untouched. The all-present case must preserve tuple order.
    fn zip_next(&self, state: Value, count: usize, available: usize) -> Option<()> {
        let mut env = Locals::from([(mir::Local::from_usize(1), state)]);
        let mut seen = HashSet::new();
        let mut bb = mir::START_BLOCK;
        let mut pulled = 0;
        while seen.insert(bb) {
            let block = &self.body.basic_blocks[bb];
            for stmt in &block.statements {
                match &stmt.kind {
                    StatementKind::Nop => {}
                    StatementKind::StorageLive(local) | StatementKind::StorageDead(local) => {
                        env.remove(local);
                    }
                    StatementKind::Assign(pair) => {
                        let value = self.zip_value(&pair.1, &env)?;
                        env.insert(pair.0.as_local()?, value);
                    }
                    _ => return None,
                }
            }
            bb = match &block.terminator().kind {
                TerminatorKind::Return => {
                    let expected = (available == count)
                        .then(|| Box::new(Value::Fields((0..count).map(Value::Item).collect())));
                    return (pulled == count.min(available + 1)
                        && env.remove(&mir::RETURN_PLACE)? == Value::Option(expected))
                    .then_some(());
                }
                TerminatorKind::Goto { target } => *target,
                TerminatorKind::Drop { place, target, .. }
                    if !self.place_ty(*place).needs_drop(
                        self.tcx(),
                        ty::TypingEnv::post_analysis(self.tcx(), self.lower.id),
                    ) =>
                {
                    *target
                }
                TerminatorKind::SwitchInt { discr, targets } => {
                    let Value::Tag(tag) = read(discr.place()?, &env)? else {
                        return None;
                    };
                    targets.target_for_value(tag)
                }
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } => {
                    let ty::FnDef(id, _) = *self.place_ty_of(func).kind() else {
                        return None;
                    };
                    let [arg] = args.as_ref() else { return None };
                    if !self.tcx().is_lang_item(id, LangItem::IteratorNext)
                        || read(arg.node.place()?, &env)? != Value::Cursor(pulled)
                        || pulled >= count
                        || pulled > available
                    {
                        return None;
                    }
                    let item = (pulled < available).then(|| Box::new(Value::Item(pulled)));
                    env.insert(destination.as_local()?, Value::Option(item));
                    pulled += 1;
                    *next
                }
                _ => return None,
            };
        }
        None
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    pub(in crate::lower) fn prove_slice_zip(
        &mut self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
        output: Ty<'tcx>,
        count: usize,
    ) -> Option<()> {
        let tcx = self.tcx;
        if id.is_local()
            || !(2..=16).contains(&count)
            || !output.is_adt()
            || args.has_non_region_param()
            || args.has_escaping_bound_vars()
            || output.has_non_region_param()
            || track_caller(tcx, id)
        {
            return None;
        }
        // Require the standard identity IntoIterator blanket implementation.
        // A custom conversion could observe or change the factory result.
        let into = tcx.lang_items().get(LangItem::IntoIterIntoIter)?;
        let iter_args = tcx.mk_args(&[output.into()]);
        let (conversion, site) = self.resolved(into, iter_args);
        if conversion == into || conversion.krate != into.krate || site != iter_args {
            return None;
        }
        let input = Value::Fields((0..count).map(Value::Slice).collect());
        let mut factory = MirInline::chunk_body(self, id, args, 0).ok()?;
        let state = factory.zip_factory(input)?;
        let next = tcx.lang_items().get(LangItem::IteratorNext)?;
        let (method, site) = self.resolved(next, iter_args);
        if method == next || track_caller(tcx, method) {
            return None;
        }
        let advance = MirInline::chunk_body(self, method, site, 0).ok()?;
        for available in 0..=count {
            advance.zip_next(state.clone(), count, available)?;
        }
        Some(())
    }
}
