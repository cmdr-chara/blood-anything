//! A projected cursor can be consumed locally without materialising a Vec.
//! Prove the only two uses of each Peekable are an immediate emptiness test
//! and a consuming for loop. Leave the loop body and its exits to Lower.
use super::*;
use hir::{
    ExprKind as E,
    intravisit::{self, Visitor},
};

pub(crate) struct Stream {
    pub binding: hir::HirId,
    pub empty: hir::HirId,
    pub source: hir::HirId,
    pub start: DefId,
    pub next: DefId,
    pub param: String,
}

pub(crate) enum Plan {
    Loops(Vec<Stream>),
    Forward(DefId, u128),
}

#[derive(Default)]
struct Scan<'tcx> {
    uses: HashMap<hir::HirId, Vec<hir::HirId>>,
    blocks: Vec<&'tcx hir::Block<'tcx>>,
    closure: bool,
}

impl<'tcx> Visitor<'tcx> for Scan<'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Path(hir::QPath::Resolved(_, path)) = e.kind
            && let Res::Local(id) = path.res
        {
            self.uses.entry(id).or_default().push(e.hir_id);
        }
        self.closure |= matches!(e.kind, E::Closure(_));
        intravisit::walk_expr(self, e);
    }

    fn visit_block(&mut self, block: &'tcx hir::Block<'tcx>) {
        intravisit::walk_block(self, block);
        self.blocks.push(block);
    }
}

fn binding(param: &hir::Param<'_>) -> Option<hir::HirId> {
    let PatKind::Binding(_, id, _, None) = param.pat.kind else {
        return None;
    };
    Some(id)
}

fn stream<'tcx>(
    program: &Program<'tcx>,
    key: Key<'tcx>,
    check: &TypeckResults<'tcx>,
    scan: &Scan<'tcx>,
    statements: &[hir::Stmt<'tcx>],
    data: hir::HirId,
) -> Option<(Stream, hir::HirId)> {
    let tcx = program.types.tcx;
    let [init, guard, rest @ ..] = statements else {
        return None;
    };
    let hir::StmtKind::Let(local) = init.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::MUT, binding, _, None) = local.pat.kind else {
        return None;
    };
    let peekable = local.init?;
    let E::MethodCall(_, enumerate, [], _) = peekable.kind else {
        return None;
    };
    let E::MethodCall(_, constructor, [], _) = enumerate.kind else {
        return None;
    };
    let E::MethodCall(_, engine, [input], _) = constructor.kind else {
        return None;
    };
    let env = ty::TypingEnv::post_analysis(tcx, key.id);
    let iterator_method = |e: &Expr<'tcx>, receiver: &Expr<'tcx>, name: &str| {
        let id = check.type_dependent_def_id(e.hir_id)?;
        (tcx.trait_of_assoc(id) == tcx.lang_items().iterator_trait()
            && tcx.item_name(id).as_str() == name
            && check.expr_adjustments(e).is_empty()
            && !crate::lower::iterator_method_overridden(tcx, env, id, check.expr_ty(receiver)))
        .then_some(())
    };
    iterator_method(peekable, enumerate, "peekable")?;
    iterator_method(enumerate, constructor, "enumerate")?;
    let cursor = check.expr_ty(constructor);
    if local.els.is_some()
        || !check.expr_adjustments(constructor).is_empty()
        || !crate::types::is_std_iter_peekable(tcx, check.expr_ty(peekable))
        || crate::types::enumerate_cursor_inner(tcx, check.expr_ty(enumerate)) != Some(cursor)
        || loan_path_local(check, input) != Some(data)
        || !builtin_reborrow(check.expr_adjustments(input))
        || !builtin_reborrow(check.expr_adjustments(engine))
    {
        return None;
    }
    let start = check.type_dependent_def_id(constructor.hir_id)?;
    let start_fn = program.functions.get(&Key::original(start))?;
    start_fn.cursor_constructor.as_ref()?;
    let next = tcx.lang_items().get(crate::LangItem::IteratorNext)?;
    let next = ty::Instance::try_resolve(tcx, env, next, tcx.mk_args(&[cursor.into()])).ok()??;
    let ty::InstanceKind::Item(next) = next.def else {
        return None;
    };
    let advance = program
        .functions
        .get(&Key::original(next))?
        .cursor
        .as_ref()?;
    if advance.record.is_none() && advance.metadata.is_none() {
        return None;
    }

    let hir::StmtKind::Expr(test) = guard.kind else {
        return None;
    };
    let E::If(empty, _, None) = test.kind else {
        return None;
    };
    let empty = match empty.kind {
        E::DropTemps(inner) => inner,
        _ => empty,
    };
    let E::MethodCall(_, peek, [], _) = empty.kind else {
        return None;
    };
    let E::MethodCall(_, receiver, [], _) = peek.kind else {
        return None;
    };
    let predicate = check.type_dependent_def_id(empty.hir_id)?;
    let method = check.type_dependent_def_id(peek.hir_id)?;
    if !program.types.is_option_method(predicate)
        || tcx.item_name(predicate).as_str() != "is_none"
        || method.is_local()
        || tcx.trait_of_assoc(method).is_some()
        || tcx.item_name(method).as_str() != "peek"
        || loan_path_local(check, receiver) != Some(binding)
    {
        return None;
    }
    let source = rest.iter().find_map(|s| {
        let hir::StmtKind::Expr(expr) = s.kind else {
            return None;
        };
        let E::DropTemps(inner) = expr.kind else {
            return None;
        };
        let E::Match(head, [arm], hir::MatchSource::ForLoopDesugar) = inner.kind else {
            return None;
        };
        let E::Loop(_, None, hir::LoopSource::ForLoop, _) = arm.body.kind else {
            return None;
        };
        let E::Call(_, [source]) = head.kind else {
            return None;
        };
        (loan_path_local(check, source) == Some(binding)
            && check.expr_ty(source) == check.expr_ty(head))
        .then_some(source)
    })?;
    if scan.uses.get(&binding)?.as_slice() != [receiver.hir_id, source.hir_id] {
        return None;
    }
    Some((
        Stream {
            binding,
            empty: empty.hir_id,
            source: source.hir_id,
            start,
            next,
            param: String::new(),
        },
        engine.hir_id,
    ))
}

fn loops<'tcx>(program: &Program<'tcx>, key: Key<'tcx>) -> Option<(Plan, Vec<String>)> {
    let f = &program.functions[&key];
    if f.todo.is_some()
        || f.params.len() != 4
        || f.generics.len() != 1
        || f.params[2].1 != "u64"
        || !matches!(f.output.as_str(), "BaCowBytes" | "BaCowStr")
    {
        return None;
    }
    let tcx = program.types.tcx;
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    let check = tcx.typeck_body(body.id());
    let [owner, input, _, replacement] = body.params else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, root, _, None) = owner.pat.kind else {
        return None;
    };
    let PatKind::Binding(hir::BindingMode::NONE, data, _, None) = input.pat.kind else {
        return None;
    };
    let sig = normalized_signature(tcx, key).ok()?;
    if !matches!(sig.inputs()[0].kind(), ty::Ref(_, _, hir::Mutability::Not))
        || sig.inputs()[2] != tcx.types.usize
        || !matches!(sig.inputs()[3].kind(), ty::Param(_))
        || binding(replacement).is_none()
    {
        return None;
    }
    let mut scan = Scan::default();
    scan.visit_expr(body.value);
    if scan.closure {
        return None;
    }
    let mut streams = vec![];
    let mut starts = vec![];
    let mut bounds = vec![];
    let mut uses = HashSet::new();
    for block in &scan.blocks {
        for i in 0..block.stmts.len() {
            if let Some((mut stream, receiver)) =
                stream(program, key, check, &scan, &block.stmts[i..], data)
            {
                let start = &program.functions[&Key::original(stream.start)];
                let next = program.functions[&Key::original(stream.next)]
                    .cursor
                    .as_ref()?;
                if start.params[1].1 != f.params[1].1 {
                    return None;
                }
                let param = format!("BaCursor{}", streams.len());
                starts.push(format!("{}<{param}>", start.cursor_witness.as_ref()?));
                bounds.push(format!("{param}: {} + std.Storable", next.witness));
                stream.param = param;
                streams.push(stream);
                uses.insert(receiver);
            }
        }
    }
    if streams.is_empty() || uses != scan.uses.get(&root)?.iter().copied().collect() {
        return None;
    }
    bounds.insert(0, format!("BaEngine: {}", starts.join(" + ")));
    Some((Plan::Loops(streams), bounds))
}

fn forward<'tcx>(program: &Program<'tcx>, key: Key<'tcx>) -> Option<(Plan, Vec<String>)> {
    let f = &program.functions[&key];
    if f.todo.is_some()
        || f.params.len() != 3
        || f.generics.len() != 1
        || !matches!(f.output.as_str(), "BaCowBytes" | "BaCowStr")
    {
        return None;
    }
    let tcx = program.types.tcx;
    let body = tcx.hir_body_owned_by(key.id.expect_local());
    if body.params.len() != 3 {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let tail = direct_tail(body.value)?;
    let E::MethodCall(_, receiver, [input, limit, value], _) = tail.kind else {
        return None;
    };
    let target = check.type_dependent_def_id(tail.hir_id)?;
    let callee = program.functions.get(&Key::original(target))?;
    let Plan::Loops(_) = callee.cursor_loop.as_ref()? else {
        return None;
    };
    let E::Lit(literal) = limit.kind else {
        return None;
    };
    let rustc_ast::LitKind::Int(n, _) = literal.node else {
        return None;
    };
    for (param, arg) in body.params.iter().zip([receiver, input, value]) {
        if loan_path_local(check, arg) != Some(binding(param)?)
            || !builtin_reborrow(check.expr_adjustments(arg))
        {
            return None;
        }
    }
    let sig = normalized_signature(tcx, key).ok()?;
    let called = normalized_signature(tcx, Key::original(target)).ok()?;
    if sig.inputs() != [called.inputs()[0], called.inputs()[1], called.inputs()[3]]
        || callee.generics.last()? != &f.generics[0]
        || check.expr_ty(limit) != tcx.types.usize
        || !check.expr_adjustments(tail).is_empty()
        || f.output != callee.output
    {
        return None;
    }
    Some((
        Plan::Forward(target, n.get()),
        callee.generics[..callee.generics.len() - 1].to_vec(),
    ))
}

pub(super) fn prepare<'tcx>(program: &mut Program<'tcx>, ids: &[Key<'tcx>]) {
    let mut selected = vec![];
    for wrappers in [false, true] {
        for &key in ids {
            let plan = if wrappers {
                forward(program, key)
            } else {
                loops(program, key)
            };
            if let Some((plan, bounds)) = plan {
                let f = program.functions.get_mut(&key).unwrap();
                f.params[0].1 = "[BaEngine; 1]".into();
                f.owned.insert(f.params.len() - 1);
                selected.push(key);
                f.generics.splice(..0, bounds);
                f.cursor_loop = Some(plan);
            }
        }
    }
    // Compare the original bounds before adding the ownership requirement.
    // The caller transfers the replacer to a mutable local. A record
    // carrying a borrowed slice cannot supply that owner.
    for key in selected {
        let f = program.functions.get_mut(&key).unwrap();
        let param = &f.params.last().unwrap().1;
        ensure_generic_bound(&mut f.generics, param, "std.Storable");
    }
}
