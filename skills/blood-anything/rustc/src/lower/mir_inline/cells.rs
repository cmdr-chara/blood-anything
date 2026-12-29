//! Non-escaping Rc<RefCell<T>> graphs. Only scalar values cross the
//! function boundary. One slot identifies an allocation, including while a
//! guard is live. MIR moves copy its index; Clone and successful upgrades retain it.
//! Slot zero denotes an unsuccessful try_borrow or Weak::upgrade.
use super::*;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind {
    Cell,
    Owner,
    Wrapper,
    Weak,
    Reader,
    Writer,
    TryRead,
    TryWrite,
    Upgrade,
}

pub(super) struct Cells<'tcx> {
    tcx: TyCtxt<'tcx>,
    payload: Ty<'tcx>,
}

fn scalar(ty: Ty<'_>) -> bool {
    matches!(ty.kind(), ty::Int(_) | ty::Uint(_) | ty::Bool) && !wide_int(ty)
}

fn cell_payload<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
    let ty::Adt(def, args) = *ty.kind() else {
        return None;
    };
    tcx.is_diagnostic_item(sym::RefCell, def.did())
        .then(|| args.type_at(0))
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub(crate) fn has_local_cells(&self) -> bool {
        self.key.args.is_none()
            && self.tcx.is_mir_available(self.id)
            && self.tcx.generics_of(self.id).count() == 0
            && self.check.raw.node_types().items().any(|(_, ty)| {
                matches!(*ty.kind(), ty::Adt(def, args)
                    if self.tcx.is_diagnostic_item(sym::Rc, def.did())
                    && cell_payload(self.tcx, args.type_at(0)).is_some())
            })
    }

    fn cell_data(&self, value: Ty<'tcx>) -> bool {
        if scalar(value) {
            return true;
        }
        let ty::Adt(def, args) = *value.kind() else {
            return false;
        };
        def.is_struct()
            && def.did().is_local()
            && args.is_empty()
            && self.program.types.is_copy(value)
            && def.all_fields().all(|field| {
                !field
                    .name
                    .as_str()
                    .starts_with(|c: char| c.is_ascii_digit())
                    && scalar(field.ty(self.tcx, args).skip_normalization())
            })
    }

    pub(crate) fn local_cells(&mut self) -> Code {
        let tcx = self.tcx;
        let body = tcx.optimized_mir(self.id);
        let params = &self.program.functions[&self.key].params;
        if body.arg_count != params.len()
            || !body.args_iter().all(|arg| scalar(body.local_decls[arg].ty))
            || !(body.return_ty().is_unit() || scalar(body.return_ty()))
            || params.iter().any(|(name, _)| name.starts_with("baM"))
        {
            return Err("escaping cell or unsupported input".into());
        }
        let payload = body
            .local_decls
            .iter()
            .find_map(|decl| {
                let ty::Adt(def, args) = *decl.ty.kind() else {
                    return None;
                };
                if !tcx.is_diagnostic_item(sym::Rc, def.did())
                    || !self.program.types.global_allocator(args)
                {
                    return None;
                }
                cell_payload(tcx, args.type_at(0)).filter(|ty| self.cell_data(*ty))
            })
            .ok_or("no local cell")?;
        let cells = Cells { tcx, payload };
        let args = ty::GenericArgs::identity_for_item(tcx, self.id);
        let mut env = HashMap::new();
        let mut declarations = Vec::new();
        for (i, arg) in body.args_iter().enumerate() {
            let name = slot_name(arg);
            let ty = body.local_decls[arg].ty;
            declarations.push(format!("let {name}: {} = {}", self.ty(ty)?, params[i].0));
            env.insert(
                arg,
                MirValue {
                    text: name,
                    ty,
                    shape: MirShape::Plain,
                },
            );
        }
        let mut machine = MirInline {
            lower: self,
            body,
            args,
            depth: 0,
            frame: MirInline::next_frame(),
            aliases: RefCell::default(),
            alias_shapes: RefCell::default(),
            closures: RefCell::default(),
            closure_refs: RefCell::default(),
            affine_aliases: Default::default(),
            machine_in_entry_prelude: std::cell::Cell::new(false),
            machine_loop_writes: Default::default(),
            machine_write_blocks: Default::default(),
            machine_current_bb: std::cell::Cell::new(mir::BasicBlock::ZERO),
            machine_cyclic_blocks: Default::default(),
            machine_emitted_sound: true,
            machine_current_cyclic: std::cell::Cell::new(false),
            // All non-Copy values here are indices. A MIR move transfers the
            // index without cloning the underlying Rust value.
            machine: false,
            has_bounds_check: false,
            enum_constraints: Vec::new(),
            fmt_tail: false,
            mutable_view_declarations: Vec::new(),
            option_wrapped: std::cell::RefCell::new(std::collections::HashSet::new()),
        };
        let rendered = machine.lower.ty(payload)?;
        let zero = machine.machine_zero(payload)?;
        declarations.extend([
            format!("let baMValues: Vec<{rendered}> = [{zero}]"),
            "let baMStrong: Vec<u64> = [0u64]".into(),
            "let baMWeak: Vec<u64> = [0u64]".into(),
            "let baMLoans: Vec<i64> = [0i64]".into(),
            "let baMFree: Vec<u64> = []".into(),
        ]);
        for (local, decl) in body.local_decls.iter_enumerated() {
            let ty = decl.ty;
            if scalar(ty)
                || ty == payload
                || ty.is_unit()
                || matches!(ty.kind(), ty::Tuple(ts) if ts.iter().all(scalar))
            {
                continue;
            }
            let name = slot_name(local);
            let text = if let ty::Ref(_, inner, _) = *ty.kind()
                && inner == payload
            {
                format!("baMValues[{name}]")
            } else {
                let kind = cells
                    .kind(ty.peel_refs())
                    .ok_or_else(|| format!("unsupported cell local {ty}"))?;
                if matches!(ty.kind(), ty::Ref(_, inner, _) if inner.is_ref()) {
                    return Err("nested reference".into());
                }
                if kind == Kind::Cell && !ty.is_ref() {
                    declarations.push(format!("let {name}: {rendered} = {zero}"));
                    env.insert(
                        local,
                        MirValue {
                            text: name,
                            ty,
                            shape: MirShape::Plain,
                        },
                    );
                    continue;
                }
                name.clone()
            };
            declarations.push(format!("let {name}: u64 = 0u64"));
            env.insert(
                local,
                MirValue {
                    text,
                    ty,
                    shape: MirShape::Plain,
                },
            );
        }
        machine.eval_machine_seeded(env, declarations, Some(&cells))
    }
}

fn slot_name(local: mir::Local) -> String {
    format!("baMa0x{}", local.as_usize())
}

impl<'tcx> Cells<'tcx> {
    fn kind(&self, ty: Ty<'tcx>) -> Option<Kind> {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *ty.kind() else {
            return None;
        };
        let id = def.did();
        if id.is_local() {
            if !def.is_struct() || tcx.adt_destructor(id).is_some() {
                return None;
            }
            let [field] = def.non_enum_variant().fields.raw.as_slice() else {
                return None;
            };
            let ty::Adt(rc, args) = *field.ty(tcx, args).skip_normalization().kind() else {
                return None;
            };
            return (tcx.is_diagnostic_item(sym::Rc, rc.did())
                && cell_payload(tcx, args.type_at(0)) == Some(self.payload))
            .then_some(Kind::Wrapper);
        }
        let inner = args.types().next()?;
        if inner == self.payload {
            return match tcx.def_path_str(id).as_str() {
                "std::cell::Ref" | "core::cell::Ref" => Some(Kind::Reader),
                "std::cell::RefMut" | "core::cell::RefMut" => Some(Kind::Writer),
                _ if tcx.is_diagnostic_item(sym::RefCell, id) => Some(Kind::Cell),
                _ => None,
            };
        }
        if cell_payload(tcx, inner) == Some(self.payload) {
            if tcx.is_diagnostic_item(sym::Rc, id) {
                return Some(Kind::Owner);
            }
            if matches!(
                tcx.def_path_str(id).as_str(),
                "std::rc::Weak" | "alloc::rc::Weak"
            ) {
                return Some(Kind::Weak);
            }
        }
        if tcx.is_diagnostic_item(sym::Result, id) {
            return match self.kind(inner)? {
                Kind::Reader => Some(Kind::TryRead),
                Kind::Writer => Some(Kind::TryWrite),
                _ => None,
            };
        }
        if tcx.is_lang_item(id, LangItem::Option) && self.kind(inner) == Some(Kind::Owner) {
            return Some(Kind::Upgrade);
        }
        None
    }

    pub(super) fn slot(&self, place: mir::Place<'tcx>) -> Code {
        // Wrappers and the successful variants of try_borrow and upgrade
        // carry their sole handle in the same slot as the aggregate.
        match place.projection.as_slice() {
            [] => Ok(slot_name(place.local)),
            [
                mir::PlaceElem::Downcast(..),
                mir::PlaceElem::Field(field, ty),
            ] if field.as_usize() == 0
                && matches!(
                    self.kind(*ty),
                    Some(Kind::Reader | Kind::Writer | Kind::Owner)
                ) =>
            {
                Ok(slot_name(place.local))
            }
            [mir::PlaceElem::Field(field, ty)]
                if field.as_usize() == 0 && self.kind(*ty) == Some(Kind::Owner) =>
            {
                Ok(slot_name(place.local))
            }
            _ => Err("projected cell handle".into()),
        }
    }

    pub(super) fn operand(
        &self,
        machine: &mut MirInline<'_, '_, 'tcx>,
        operand: &mir::Operand<'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
    ) -> Result<MirValue<'tcx>, String> {
        let ty = machine.place_ty_of(operand);
        if self.kind(ty.peel_refs()).is_some() {
            let (mir::Operand::Move(place) | mir::Operand::Copy(place)) = operand else {
                return Err("non-local cell operand".into());
            };
            return Ok(machine.value(self.slot(*place)?, ty));
        }
        machine.eval_operand(operand, env)
    }

    pub(super) fn assign(
        &self,
        machine: &mut MirInline<'_, '_, 'tcx>,
        env: &HashMap<mir::Local, MirValue<'tcx>>,
        dest: mir::Place<'tcx>,
        value: &mir::Rvalue<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let ty = machine.place_ty(dest);
        if let mir::Rvalue::Discriminant(place) = value {
            let base = machine.place_ty(*place);
            if !matches!(
                self.kind(base),
                Some(Kind::TryRead | Kind::TryWrite | Kind::Upgrade)
            ) {
                return Err("unsupported cell discriminant".into());
            }
            let def = base.ty_adt_def().ok_or("cell enum")?;
            let suffix = machine.lower.ty(ty)?;
            let width = machine
                .lower
                .scalar_width(ty)
                .ok_or("cell discriminant type")?;
            let mut success = None;
            let mut failure = None;
            for (index, discr) in def.discriminants(self.tcx) {
                let value = machine.lower.render_scalar(ty, discr.val, width, &suffix)?;
                match def.variant(index).name.as_str() {
                    "Some" | "Ok" => success = Some(value),
                    "None" | "Err" => failure = Some(value),
                    _ => return Err("unexpected cell variant".into()),
                }
            }
            lines.push(format!(
                "{} = (if {} != 0u64 {{ {} }} else {{ {} }})",
                self.slot(dest)?,
                self.slot(*place)?,
                success.ok_or("missing success")?,
                failure.ok_or("missing failure")?
            ));
            return Ok(true);
        }
        if ty.is_ref() || self.kind(ty).is_some() {
            let source = match value {
                mir::Rvalue::Aggregate(_, fields)
                    if self.kind(ty) == Some(Kind::Wrapper)
                        && let [mir::Operand::Move(place)] = fields.raw.as_slice() =>
                {
                    *place
                }
                mir::Rvalue::Ref(_, _, place)
                    if self
                        .kind(machine.place_ty(*place))
                        .is_some_and(|kind| kind != Kind::Cell) =>
                {
                    *place
                }
                mir::Rvalue::Use(mir::Operand::Move(place) | mir::Operand::Copy(place), _)
                    if machine.place_ty(*place) == ty =>
                {
                    *place
                }
                _ => return Err("unsupported cell assignment".into()),
            };
            lines.push(format!("{} = {}", self.slot(dest)?, self.slot(source)?));
            return Ok(true);
        }
        // Only dereference a pointer returned by the guard's Deref/DerefMut.
        // Ordinary references to scalar locals cannot enter this path.
        match value {
            mir::Rvalue::Use(..)
            | mir::Rvalue::BinaryOp(..)
            | mir::Rvalue::UnaryOp(..)
            | mir::Rvalue::Cast(..) => (),
            mir::Rvalue::Aggregate(_, fields)
                if ty == self.payload || (fields.is_empty() && ty.is_unit()) =>
            {
                ()
            }
            _ => return Err("unsupported scalar cell operation".into()),
        }
        if !dest.projection.is_empty() {
            if !matches!(
                dest.projection.as_slice(),
                [mir::PlaceElem::Deref] | [mir::PlaceElem::Deref, mir::PlaceElem::Field(..)]
            ) {
                return Err("projected cell write".into());
            }
            let rhs = machine.eval_rvalue(value, ty, env)?;
            let target = machine.eval_place(dest, env)?;
            lines.push(format!("{} = {}", target.text, rhs.text));
            return Ok(true);
        }
        Ok(false)
    }

    pub(super) fn release(
        &self,
        ty: Ty<'tcx>,
        slot: String,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let kind = self.kind(ty).ok_or("unexpected cell drop")?;
        let action = match kind {
            Kind::Reader | Kind::TryRead => format!("baMLoans[{slot}] -= 1i64"),
            Kind::Writer | Kind::TryWrite => format!("baMLoans[{slot}] = 0i64"),
            Kind::Owner | Kind::Wrapper | Kind::Weak | Kind::Upgrade => {
                let count = if kind == Kind::Weak {
                    "baMWeak"
                } else {
                    "baMStrong"
                };
                format!(
                    "{count}[{slot}] -= 1u64\nif baMStrong[{slot}] == 0u64 && baMWeak[{slot}] == 0u64 {{ baMFree.push({slot}) }}"
                )
            }
            Kind::Cell => return Err("unexpected RefCell drop".into()),
        };
        lines.push(format!("if {slot} != 0u64 {{\n{action}\n}}"));
        Ok(())
    }

    pub(super) fn call(
        &self,
        machine: &MirInline<'_, '_, 'tcx>,
        id: DefId,
        generics: ty::GenericArgsRef<'tcx>,
        args: &[MirValue<'tcx>],
        destination: mir::Place<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let tcx = self.tcx;
        if id.is_local()
            || !matches!(tcx.crate_name(id.krate).as_str(), "core" | "alloc")
            || tcx.intrinsic(id).is_some()
            || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
        {
            return Err("unverified cell call".into());
        }
        let dest = self.slot(destination)?;
        let output = machine.place_ty(destination);
        let first = args.first().ok_or("missing cell receiver")?;
        let src = &first.text;
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::mem::drop" | "std::mem::drop"
        ) {
            return self.release(first.ty, src.clone(), lines);
        }
        let name = tcx.item_name(id);
        let receiver = self.kind(first.ty.peel_refs());
        if let Some(tr) = tcx.trait_of_assoc(id) {
            let owner = self
                .kind(generics.type_at(0))
                .ok_or("unknown cell trait receiver")?;
            if receiver != Some(owner) || args.len() != 1 {
                return Err("unexpected cell trait call".into());
            }
            if tcx.is_lang_item(tr, LangItem::Clone) && name.as_str() == "clone" {
                let counts = match owner {
                    Kind::Owner => "baMStrong",
                    Kind::Wrapper => {
                        let (method, _) = machine.lower.resolved(id, generics);
                        if !tcx.impl_of_assoc(method).is_some_and(|imp| {
                            tcx.is_automatically_derived(imp)
                                && tcx.def_span(imp).in_derive_expansion()
                        }) {
                            return Err("custom cell wrapper clone".into());
                        }
                        "baMStrong"
                    }
                    Kind::Weak => "baMWeak",
                    _ => return Err("unsupported cell clone".into()),
                };
                lines.push(format!("{counts}[{src}] += 1u64"));
            } else if !(Some(tr) == tcx.lang_items().deref_trait()
                && name.as_str() == "deref"
                && matches!(owner, Kind::Owner | Kind::Reader | Kind::Writer)
                || Some(tr) == tcx.lang_items().deref_mut_trait()
                    && name.as_str() == "deref_mut"
                    && owner == Kind::Writer)
            {
                return Err("unsupported cell trait".into());
            }
            lines.push(format!("{dest} = {src}"));
            return Ok(());
        }
        let imp = tcx.impl_of_assoc(id).ok_or("non-method cell operation")?;
        let implementing = tcx
            .type_of(imp)
            .skip_binder()
            .ty_adt_def()
            .ok_or("unknown cell implementation")?;
        let constructor = name.as_str() == "new";
        let base = if constructor {
            output
        } else {
            first.ty.peel_refs()
        };
        if base.ty_adt_def() != Some(implementing) {
            return Err("wrong cell method owner".into());
        }
        let kind = self.kind(base).ok_or("unsupported cell receiver")?;
        let expr = match (kind, name.as_str(), args) {
            (Kind::Cell, "new", [_]) => src.clone(),
            (Kind::Owner, "new", [_]) if receiver == Some(Kind::Cell) => {
                lines.push(format!(
                    "if baMFree.len() == 0u64 {{
{dest} = baMValues.len()
baMValues.push({src})
baMStrong.push(1u64)
baMWeak.push(0u64)
baMLoans.push(0i64)
}} else {{
{dest} = baMFree.pop() ?? 0u64
baMValues[{dest}] = {src}
baMStrong[{dest}] = 1u64
}}"
                ));
                return Ok(());
            }
            (Kind::Owner | Kind::Weak, "ptr_eq", [_, other]) => {
                format!("({src} == {})", other.text)
            }
            (Kind::Owner | Kind::Weak, "strong_count", [_]) => format!("baMStrong[{src}]"),
            (Kind::Owner | Kind::Weak, "weak_count", [_]) => {
                format!("(if baMStrong[{src}] == 0u64 {{ 0u64 }} else {{ baMWeak[{src}] }})")
            }
            (Kind::Owner, "downgrade", [_]) => {
                lines.push(format!("baMWeak[{src}] += 1u64"));
                src.clone()
            }
            (Kind::Weak, "upgrade", [_]) => {
                lines.push(format!("if baMStrong[{src}] > 0u64 {{ baMStrong[{src}] += 1u64\n{dest} = {src} }} else {{ {dest} = 0u64 }}"));
                return Ok(());
            }
            (
                Kind::Cell,
                method @ ("borrow" | "borrow_mut" | "try_borrow" | "try_borrow_mut"),
                [_],
            ) if first.ty.is_ref() => {
                let (allowed, change) = if method.ends_with("_mut") {
                    ("== 0i64", "= -1i64")
                } else {
                    (">= 0i64", "+= 1i64")
                };
                let conflict = if method.starts_with("try_") {
                    format!("{dest} = 0u64")
                } else {
                    "assert false".into()
                };
                lines.push(format!("if baMLoans[{src}] {allowed} {{\nbaMLoans[{src}] {change}\n{dest} = {src}\n}} else {{ {conflict} }}"));
                return Ok(());
            }
            (Kind::TryRead | Kind::TryWrite, "is_ok", [_]) | (Kind::Upgrade, "is_some", [_]) => {
                format!("({src} != 0u64)")
            }
            (Kind::TryRead | Kind::TryWrite, "is_err", [_]) | (Kind::Upgrade, "is_none", [_]) => {
                format!("({src} == 0u64)")
            }
            (Kind::TryRead | Kind::TryWrite | Kind::Upgrade, "unwrap", [_]) => {
                lines.push(format!("assert {src} != 0u64"));
                src.clone()
            }
            _ => return Err(format!("unsupported cell method {name}")),
        };
        lines.push(format!("{dest} = {expr}"));
        Ok(())
    }
}
