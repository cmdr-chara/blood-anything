//! Tree map entries. Blood cannot return a view out of an enum payload, so an
//! entry is a record: the lent owner, a position, and the key only if vacant.
use super::*;
use hir::ExprKind as E;

#[derive(Clone)]
pub struct SlotOwner<'tcx> {
    pub owner: Ty<'tcx>,
    pub path: String,
}

#[derive(Clone, Copy, PartialEq)]
enum Kind {
    Vacant,
    Occupied,
}

struct Slot<'tcx> {
    key: Ty<'tcx>,
    value: Ty<'tcx>,
    field: Option<String>,
    kind: Option<Kind>,
}

enum Action<'tcx> {
    Call(&'static str, Kind, Option<&'tcx Expr<'tcx>>),
    Modify(&'tcx Expr<'tcx>),
    Keep,
}

pub(crate) struct MapEntry<'tcx> {
    slot: String,
    key: String,
    value: String,
    owner: String,
    path: String,
    helper: String,
    body: Body<'tcx>,
    pub output: String,
    pub lends: bool,
    pub writes: bool,
}

enum Body<'tcx> {
    One(Action<'tcx>),
    Both(Action<'tcx>, Action<'tcx>),
    Open(&'tcx Expr<'tcx>, String),
}

fn std_entry<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> Option<(Kind, Ty<'tcx>, Ty<'tcx>)> {
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if types.tcx.crate_name(def.did().krate).as_str() != "alloc" {
        return None;
    }
    let path = types.tcx.def_path_str(def.did());
    let kind = if path.ends_with("btree_map::VacantEntry") {
        Kind::Vacant
    } else if path.ends_with("btree_map::OccupiedEntry") {
        Kind::Occupied
    } else {
        return None;
    };
    let mut parts = args.types();
    Some((kind, parts.next()?, parts.next()?))
}

fn sole_field<'tcx>(
    types: &Types<'tcx>,
    fields: &ty::VariantDef,
    args: ty::GenericArgsRef<'tcx>,
) -> Option<(String, Ty<'tcx>)> {
    let mut iter = fields.fields.iter();
    let field = iter.next()?;
    iter.next().is_none().then(|| {
        let name = field.name.as_str();
        let name = if name.starts_with(|c: char| c.is_ascii_digit()) {
            format!("field{name}")
        } else {
            name.to_string()
        };
        (name, field.ty(types.tcx, args).skip_normalization())
    })
}

fn slot_of<'tcx>(types: &Types<'tcx>, ty: Ty<'tcx>) -> Option<Slot<'tcx>> {
    if let Some((kind, key, value)) = std_entry(types, ty) {
        return Some(Slot {
            key,
            value,
            field: None,
            kind: Some(kind),
        });
    }
    let ty::Adt(def, args) = ty.kind() else {
        return None;
    };
    if !def.did().is_local() || def.has_dtor(types.tcx) {
        return None;
    }
    if def.is_struct() {
        let (name, inner) = sole_field(types, def.non_enum_variant(), args)?;
        let (kind, key, value) = std_entry(types, inner)?;
        return Some(Slot {
            key,
            value,
            field: Some(name),
            kind: Some(kind),
        });
    }
    if !def.is_enum() || def.variants().len() != 2 {
        return None;
    }
    let mut found = Vec::new();
    for variant in def.variants() {
        let (_, inner) = sole_field(types, variant, args)?;
        let slot = slot_of(types, inner)?;
        found.push((slot.kind?, slot.key, slot.value));
    }
    (found[0].0 != found[1].0 && found[0].1 == found[1].1 && found[0].2 == found[1].2).then(|| {
        Slot {
            key: found[0].1,
            value: found[0].2,
            field: Some("slot".into()),
            kind: None,
        }
    })
}

struct Openings<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    root: hir::HirId,
    found: Option<(Ty<'tcx>, Ty<'tcx>, String)>,
}

fn opening<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    call: &'tcx Expr<'tcx>,
    root: hir::HirId,
) -> Option<(Ty<'tcx>, Ty<'tcx>, String, &'tcx Expr<'tcx>)> {
    let E::MethodCall(_, receiver, [query], _) = call.kind else {
        return None;
    };
    let method = check.type_dependent_def_id(call.hir_id)?;
    let map = check.expr_ty(receiver).peel_refs();
    let (key, value) = types.tree_map_parts(map)?;
    let path = loan_field_path(check, receiver, root)?;
    (!method.is_local()
        && !path.is_empty()
        && types.tcx.opt_item_name(method)?.as_str() == "entry"
        && types
            .tcx
            .impl_of_assoc(method)
            .is_some_and(|id| types.tcx.type_of(id).skip_binder().ty_adt_def() == map.ty_adt_def()))
    .then(|| (key, value, path.join("."), query))
}

impl<'tcx> hir::intravisit::Visitor<'tcx> for Openings<'_, 'tcx> {
    fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
        if let Some((key, value, path, _)) = opening(self.types, self.check, expr, self.root) {
            self.found = Some((key, value, path));
        }
        hir::intravisit::walk_expr(self, expr);
    }
}

impl<'tcx> Types<'tcx> {
    // The lent owner is the local record around the map. A second owner for the
    // same map type would need another layout, so it disables the encoding.
    pub(crate) fn register_map_entries(&mut self) {
        let tcx = self.tcx;
        let mut owners: HashMap<(Ty<'tcx>, Ty<'tcx>), Option<SlotOwner<'tcx>>> = HashMap::new();
        for id in tcx.hir_body_owners() {
            if !matches!(tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn) {
                continue;
            }
            let sig = tcx
                .fn_sig(id)
                .instantiate_identity()
                .skip_normalization()
                .skip_binder();
            let Some(first) = sig.inputs().first() else {
                continue;
            };
            let ty::Ref(_, owner, hir::Mutability::Mut) = *first.kind() else {
                continue;
            };
            if slot_of(self, sig.output()).is_none() || owner.has_non_region_param() {
                continue;
            }
            let body = tcx.hir_body_owned_by(id);
            let [param, ..] = body.params else { continue };
            let PatKind::Binding(_, root, _, None) = param.pat.kind else {
                continue;
            };
            let mut scan = Openings {
                types: self,
                check: tcx.typeck(id),
                root,
                found: None,
            };
            hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
            let Some((key, value, path)) = scan.found else {
                continue;
            };
            let next = SlotOwner {
                owner: tcx.erase_and_anonymize_regions(owner),
                path,
            };
            owners
                .entry((
                    tcx.erase_and_anonymize_regions(key),
                    tcx.erase_and_anonymize_regions(value),
                ))
                .and_modify(|old| {
                    if !old
                        .as_ref()
                        .is_some_and(|old| old.owner == next.owner && old.path == next.path)
                    {
                        *old = None;
                    }
                })
                .or_insert(Some(next));
        }
        self.map_entries = owners
            .into_iter()
            .filter_map(|(key, owner)| Some((key, owner?)))
            .collect();
    }

    fn slot_owner(&self, slot: &Slot<'tcx>) -> Option<&SlotOwner<'tcx>> {
        let erase = |ty| self.tcx.erase_and_anonymize_regions(ty);
        self.map_entries.get(&(erase(slot.key), erase(slot.value)))
    }

    pub(crate) fn uses_map_entry(&self, ty: Ty<'tcx>) -> bool {
        !self.map_entries.is_empty()
            && ty.walk().filter_map(|arg| arg.as_type()).any(|part| {
                slot_of(self, part).is_some_and(|slot| self.slot_owner(&slot).is_some())
            })
    }

    pub(crate) fn map_slot_type(&self, ty: Ty<'tcx>) -> Option<Code> {
        std_entry(self, ty)?;
        self.slot_type(&slot_of(self, ty)?)
    }

    fn slot_type(&self, slot: &Slot<'tcx>) -> Option<Code> {
        let owner = self.slot_owner(slot)?;
        self.witness_declarations.borrow_mut().insert(
            "BaMapSlot".into(),
            "pub struct BaMapSlot<M, K> { owner: [M], at: u64, key: Option<K> }".into(),
        );
        Some(
            self.blood(owner.owner)
                .and_then(|owner| Ok(format!("BaMapSlot<{owner}, {}>", self.blood(slot.key)?))),
        )
    }

    pub(crate) fn map_entry_declaration(&self, id: DefId, name: &str) -> Option<Code> {
        if self.map_entries.is_empty() || !id.is_local() || self.tcx.def_kind(id) != DefKind::Enum {
            return None;
        }
        let ty = self
            .tcx
            .type_of(id)
            .instantiate_identity()
            .skip_normalization();
        let slot = slot_of(self, ty)?;
        Some(
            self.slot_type(&slot)?
                .map(|slot| format!("pub struct {name} {{ slot: {slot} }}")),
        )
    }
}

struct Prover<'a, 'tcx> {
    types: &'a Types<'tcx>,
    check: &'tcx TypeckResults<'tcx>,
    root: hir::HirId,
}

impl<'tcx> Prover<'_, 'tcx> {
    fn is_slot(&self, expr: &Expr<'tcx>, root: hir::HirId) -> bool {
        loan_path_local(self.check, expr) == Some(root)
            || matches!(expr.kind, E::Field(base, _)
                if loan_path_local(self.check, base) == Some(root)
                    && slot_of(self.types, self.check.expr_ty(base).peel_refs())
                        .is_some_and(|slot| slot.field.is_some()))
    }

    // Follow a local method that only forwards to the standard entry.
    fn primitive(&self, method: DefId, arity: usize) -> Option<(&'static str, Kind)> {
        let tcx = self.types.tcx;
        if let Some(local) = method.as_local() {
            let body = tcx.hir_maybe_body_owned_by(local)?;
            let check = tcx.typeck_body(body.id());
            let [receiver, rest @ ..] = body.params else {
                return None;
            };
            let PatKind::Binding(_, root, _, None) = receiver.pat.kind else {
                return None;
            };
            let inner = Prover {
                types: self.types,
                check,
                root,
            };
            let E::MethodCall(_, base, args, _) = entry_tail(body.value)?.kind else {
                return None;
            };
            let same = args.len() == rest.len()
                && args.len() == arity
                && args.iter().zip(rest).all(|(arg, param)| {
                    matches!(param.pat.kind, PatKind::Binding(_, id, _, None)
                        if loan_path_local(check, arg) == Some(id))
                });
            let next = check.type_dependent_def_id(entry_tail(body.value)?.hir_id)?;
            return (same && !next.is_local() && inner.is_slot(base, root))
                .then(|| inner.primitive(next, arity))?;
        }
        let owner = tcx
            .type_of(tcx.impl_of_assoc(method)?)
            .instantiate_identity()
            .skip_normalization();
        let (kind, ..) = std_entry(self.types, owner)?;
        let name = tcx.opt_item_name(method)?;
        let name = match (kind, name.as_str(), arity) {
            (_, "key", 0) => "key",
            (Kind::Vacant, "insert", 1) => "insert",
            (Kind::Occupied, "get", 0) => "get",
            (Kind::Occupied, "get_mut" | "into_mut", 0) => "row",
            (Kind::Occupied, "insert", 1) => "replace",
            (Kind::Occupied, "remove", 0) => "remove",
            (Kind::Occupied, "remove_entry", 0) => "remove_entry",
            _ => return None,
        };
        Some((name, kind))
    }

    fn call(&self, expr: &'tcx Expr<'tcx>, root: hir::HirId) -> Option<Action<'tcx>> {
        let E::MethodCall(_, base, args, _) = expr.kind else {
            return None;
        };
        if !self.is_slot(base, root) || args.len() > 1 {
            return None;
        }
        let (name, kind) =
            self.primitive(self.check.type_dependent_def_id(expr.hir_id)?, args.len())?;
        Some(Action::Call(name, kind, args.first()))
    }

    fn rebuilds(&self, expr: &Expr<'tcx>, root: hir::HirId) -> bool {
        let E::Call(_, [value]) = expr.kind else {
            return false;
        };
        loan_path_local(self.check, value) == Some(root)
            && self.check.expr_ty(expr) == self.check.node_type(self.root)
            && variant_kind(self.types, self.check, expr)
                == slot_of(self.types, self.check.expr_ty(value)).and_then(|slot| slot.kind)
    }

    fn arm(&self, expr: &'tcx Expr<'tcx>, root: hir::HirId) -> Option<Action<'tcx>> {
        let expr = entry_tail(expr).unwrap_or(expr);
        if self.rebuilds(expr, root) {
            return Some(Action::Keep);
        }
        if let E::Block(block, _) = expr.kind
            && let [statement] = block.stmts
            && let hir::StmtKind::Semi(run) = statement.kind
            && let E::Call(callback, [argument]) = run.kind
            && self.check.expr_ty(run).is_unit()
            && self.rebuilds(block.expr?, root)
            && let argument = reborrowed(argument)
            && matches!(self.call(argument, root)?, Action::Call("row", ..))
        {
            return Some(Action::Modify(callback));
        }
        self.call(expr, root)
    }
}

fn entry_tail<'tcx>(expr: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
    let E::Block(block, _) = expr.kind else {
        return None;
    };
    let mut run = block
        .stmts
        .iter()
        .filter(|statement| !matches!(statement.kind, hir::StmtKind::Item(_)));
    let tail = match (run.next(), block.expr) {
        (None, Some(tail)) => tail,
        (Some(only), None) if run.next().is_none() => {
            let hir::StmtKind::Semi(Expr {
                kind: E::Ret(Some(value)),
                ..
            }) = only.kind
            else {
                return None;
            };
            value
        }
        _ => return None,
    };
    Some(entry_tail(tail).unwrap_or(tail))
}

fn reborrowed<'tcx>(expr: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
    if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, inner) = expr.kind
        && let E::Unary(hir::UnOp::Deref, source) = inner.kind
    {
        return source;
    }
    expr
}

fn variant_kind<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    expr: &Expr<'tcx>,
) -> Option<Kind> {
    let E::Call(function, [_]) = expr.kind else {
        return None;
    };
    let E::Path(path) = &function.kind else {
        return None;
    };
    let Res::Def(DefKind::Ctor(hir::def::CtorOf::Variant, _), id) =
        check.qpath_res(path, function.hir_id)
    else {
        return None;
    };
    let ty::Adt(def, args) = check.expr_ty(expr).kind() else {
        return None;
    };
    let (_, inner) = sole_field(types, def.variant_with_ctor_id(id), args)?;
    slot_of(types, inner)?.kind
}

fn arm_binding<'tcx>(
    types: &Types<'tcx>,
    check: &TypeckResults<'tcx>,
    pat: &hir::Pat<'tcx>,
) -> Option<(hir::HirId, Kind)> {
    let PatKind::TupleStruct(_, [inner], _) = pat.kind else {
        return None;
    };
    let PatKind::Binding(_, id, _, None) = inner.kind else {
        return None;
    };
    let ty = check.node_type(id).peel_refs();
    let kind = std_entry(types, ty)
        .map(|parts| parts.0)
        .or_else(|| slot_of(types, ty)?.kind)?;
    Some((id, kind))
}

pub(super) fn prove<'tcx>(
    types: &Types<'tcx>,
    key: Key<'tcx>,
    sig: ty::FnSig<'tcx>,
    body: &'tcx hir::Body<'tcx>,
) -> Option<MapEntry<'tcx>> {
    let tcx = types.tcx;
    if types.map_entries.is_empty() || !key.id.is_local() {
        return None;
    }
    let check = tcx.typeck_body(body.id());
    let [param, ..] = body.params else {
        return None;
    };
    let PatKind::Binding(_, root, _, None) = param.pat.kind else {
        return None;
    };
    let input = *sig.inputs().first()?;
    let entry_ty = input.peel_refs();
    let tail = entry_tail(body.value)?;
    let make = |slot: &Slot<'tcx>, body: Body<'tcx>| -> Option<MapEntry<'tcx>> {
        let owner = types.slot_owner(slot)?;
        let place = slot
            .field
            .as_ref()
            .map_or("this".to_string(), |field| format!("this.{field}"));
        let name = types.blood(owner.owner).ok()?;
        let helper = types.name(owner.owner.ty_adt_def()?.did()).ok()?;
        Some(MapEntry {
            slot: place,
            key: types.blood(slot.key).ok()?,
            value: types.blood(slot.value).ok()?,
            owner: name,
            path: owner.path.clone(),
            helper: format!("baSlot_{helper}"),
            body,
            output: String::new(),
            lends: false,
            writes: false,
        })
    };
    let mut entry = if let Some(slot) = slot_of(types, entry_ty) {
        let prover = Prover { types, check, root };
        let body = if let E::Match(scrutinee, [first, second], _) = tail.kind {
            if slot.kind.is_some() || loan_path_local(check, scrutinee) != Some(root) {
                return None;
            }
            let mut vacant = None;
            let mut occupied = None;
            for arm in [first, second] {
                if arm.guard.is_some() {
                    return None;
                }
                let (binding, kind) = arm_binding(types, check, arm.pat)?;
                let action = prover.arm(arm.body, binding)?;
                if matches!(&action, Action::Call(_, found, _) if *found != kind) {
                    return None;
                }
                *(if kind == Kind::Vacant {
                    &mut vacant
                } else {
                    &mut occupied
                }) = Some(action);
            }
            let callback =
                [&vacant, &occupied]
                    .into_iter()
                    .flatten()
                    .find_map(|action| match action {
                        Action::Modify(callback) => Some(*callback),
                        _ => None,
                    });
            if let Some(callback) = callback {
                let [_, param] = body.params else { return None };
                let PatKind::Binding(_, id, _, None) = param.pat.kind else {
                    return None;
                };
                let ty = check.node_type(id);
                let once = matches!(ty.kind(), ty::Param(_))
                    && tcx.param_env(key.id).caller_bounds().any(|clause| {
                        clause.as_trait_clause().is_some_and(|bound| {
                            bound.skip_binder().self_ty() == ty
                                && tcx.is_lang_item(
                                    bound.skip_binder().def_id(),
                                    crate::LangItem::FnOnce,
                                )
                        })
                    });
                if loan_path_local(check, callback) != Some(id) || !once {
                    return None;
                }
            }
            Body::Both(vacant?, occupied?)
        } else {
            Body::One(prover.call(tail, root)?)
        };
        make(&slot, body)?
    } else {
        let slot = slot_of(types, sig.output())?;
        let E::Match(call, [first, second], _) = tail.kind else {
            return None;
        };
        let (key_ty, value_ty, _, query) = opening(types, check, call, root)?;
        if slot.kind.is_some()
            || slot.key != key_ty
            || slot.value != value_ty
            || !matches!(input.kind(), ty::Ref(_, _, hir::Mutability::Mut))
        {
            return None;
        }
        for arm in [first, second] {
            let (binding, kind) = arm_binding(types, check, arm.pat)?;
            let built = entry_tail(arm.body).unwrap_or(arm.body);
            let E::Call(_, [value]) = built.kind else {
                return None;
            };
            let direct = |expr| loan_path_local(check, expr) == Some(binding);
            let wrapped = matches!(value.kind, E::Struct(_, [field], hir::StructTailExpr::None) if direct(field.expr));
            if arm.guard.is_some()
                || variant_kind(types, check, built) != Some(kind)
                || !(wrapped || direct(value))
            {
                return None;
            }
        }
        let output = types.blood(sig.output()).ok()?;
        make(&slot, Body::Open(query, output))?
    };
    let row = format!("[({}, {})]", entry.key, entry.value);
    let describe = |action: &Action<'tcx>| match action {
        Action::Call("key", ..) => (entry.key.clone(), false, false),
        Action::Call("get" | "remove", ..) => (entry.value.clone(), false, false),
        Action::Call("remove_entry", ..) => {
            (format!("({}, {})", entry.key, entry.value), false, false)
        }
        Action::Call("replace", ..) => (entry.value.clone(), false, true),
        Action::Call(..) => (row.clone(), true, true),
        // Keep the exclusive entry in its original binding. A move through
        // the callback result would turn its stored loan into a read view.
        Action::Modify(_) | Action::Keep => ("()".into(), false, true),
    };
    let (output, lends, writes) = match &entry.body {
        Body::One(action) => describe(action),
        Body::Both(first, second) => {
            let (first, second) = (describe(first), describe(second));
            if first != second {
                return None;
            }
            first
        }
        Body::Open(_, output) => (output.clone(), true, true),
    };
    if output.is_empty() {
        return None;
    }
    (entry.output, entry.lends, entry.writes) = (output, lends, writes);
    Some(entry)
}

impl<'tcx> MapEntry<'tcx> {
    pub(super) fn signature(&self, f: &mut Function<'tcx>, input: Ty<'tcx>) {
        // The callback may capture, so it needs a direct closure parameter.
        if let Body::Both(first, second) = &self.body
            && [first, second]
                .into_iter()
                .any(|action| matches!(action, Action::Modify(_)))
        {
            let generic =
                std::mem::replace(&mut f.params[1].1, format!("(mut {}) -> ()", self.value));
            f.generics.retain(|name| *name != generic);
            f.owned.remove(&1);
        }
        f.output = self.output.clone();
        if matches!(self.body, Body::Open(..)) {
            f.params[0].1 = format!("[{}; 1]", self.owner);
        }
        f.params[0].0 = "this".into();
        if self.writes
            && (input.is_ref()
                || matches!(
                    self.body,
                    Body::Both(Action::Keep, Action::Modify(_))
                        | Body::Both(Action::Modify(_), Action::Keep)
                ))
        {
            f.owned.remove(&0);
            f.effects.mutable.insert(0);
        } else if !input.is_ref() {
            f.owned.insert(0);
        }
        f.shared_view_input = self.lends.then_some(0);
    }

    fn action(&self, action: &Action<'tcx>, lower: &mut Lower<'_, 'tcx>) -> Code {
        let Self {
            slot,
            path,
            helper,
            value,
            ..
        } = self;
        let rows = format!("{slot}.owner[0].{path}");
        Ok(match action {
            Action::Keep => "()".into(),
            Action::Modify(callback) => {
                let callback = lower.expr(callback)?;
                format!("{{\n    {callback}(mut {rows}[baAt].1)\n    ()\n}}")
            }
            Action::Call("key", Kind::Vacant, _) => "(baNew).clone()".into(),
            Action::Call("key", ..) => format!("({rows}[baAt].0).clone()"),
            Action::Call("get", ..) => format!("({rows}[baAt].1).clone()"),
            Action::Call("row", ..) => format!("{helper}Row(mut {slot}.owner, baAt)"),
            Action::Call("remove", ..) => format!("{helper}Take(mut {slot}.owner, baAt).1"),
            Action::Call("remove_entry", ..) => format!("{helper}Take(mut {slot}.owner, baAt)"),
            Action::Call(name, _, argument) => {
                let argument = lower.expr(argument.ok_or("missing entry value")?)?;
                if *name == "insert" {
                    format!("{helper}Put(mut {slot}.owner, baAt, baNew, {argument})")
                } else {
                    format!(
                        "{{\n    let baOld: {value} = ({rows}[baAt].1).clone()\n    {rows}[baAt].1 = {argument}\n    baOld\n}}"
                    )
                }
            }
        })
    }

    pub(super) fn render(&self, types: &Types<'tcx>, lower: &mut Lower<'_, 'tcx>) -> Code {
        let Self {
            slot,
            path,
            helper,
            key,
            value,
            owner,
            ..
        } = self;
        types.witness_declarations.borrow_mut().insert(helper.clone(), format!(
            "fn {helper}Row(mut owner: [{owner}], at: u64) -> [({key}, {value})] from {{ owner }} {{ owner[0].{path}.slice_mut(at, at + 1) }}
fn {helper}Put(mut owner: [{owner}], at: u64, key: {key}, move value: {value}) -> [({key}, {value})] from {{ owner }} {{
    match (try owner[0].{path}.insert(at, ((key).clone(), move value))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
    owner[0].{path}.slice_mut(at, at + 1)
}}
fn {helper}Take(mut owner: [{owner}], at: u64) -> ({key}, {value}) {{
    match (try owner[0].{path}.remove(at)) {{ .Ok(baPair) => move baPair, .Err(_) => {{ assert false }} }}
}}"
        ));
        let missing = "{ assert false }";
        let (vacant, occupied) = match &self.body {
            Body::Open(query, output) => {
                let query = lower.expr(query)?;
                return Ok(format!("{{
    let baKey: {key} = {query}
    let baAt: u64 = 0
    while baAt < this[0].{path}.len() && this[0].{path}[baAt].0 < baKey {{ baAt = baAt + 1 }}
    let baFound: bool = baAt < this[0].{path}.len() && this[0].{path}[baAt].0 == baKey
    {output} {{ slot: BaMapSlot<{owner}, {key}> {{ owner: this[..], at: baAt, key: if baFound {{ .None }} else {{ .Some(move baKey) }} }} }}
}}"));
            }
            Body::One(action @ Action::Call(_, Kind::Occupied, _)) => {
                let code = self.action(action, lower)?;
                return Ok(format!("{{\n    let baAt: u64 = {slot}.at\n    {code}\n}}"));
            }
            Body::One(action) => (self.action(action, lower)?, missing.to_string()),
            Body::Both(vacant, occupied) => {
                (self.action(vacant, lower)?, self.action(occupied, lower)?)
            }
        };
        Ok(format!(
            "{{
    let baAt: u64 = {slot}.at
    let baKey: Option<{key}> = ({slot}.key).clone()
    match baKey {{ .Some(baNew) => {vacant}, .None => {occupied} }}
}}"
        ))
    }
}
