// Trait witnesses for a local generic type whose parameters stay open, such as
// "impl<P: BaConst_u64> Field for PrimeField<P>". They are emitted only when a
// translated body names one as an argument.
use super::*;
use crate::types::type_param_name;
use hir::ExprKind as E;

#[derive(Default)]
pub(super) struct GenericImpls {
    pub definitions: BTreeMap<String, String>,
    pub copies: BTreeSet<(String, String)>,
}

// The only local impl of the trait for this type constructor, provided it
// covers every instantiation of the constructor.
pub(crate) fn covering_impl<'tcx>(tcx: TyCtxt<'tcx>, tr: DefId, ty: Ty<'tcx>) -> Option<DefId> {
    let ty::Adt(def, _) = ty.kind() else {
        return None;
    };
    if !def.did().is_local() {
        return None;
    }
    let mut candidates = tcx.all_impls(tr).filter(|&imp| {
        let own = tcx.type_of(imp).instantiate_identity().skip_normalization();
        matches!(own.kind(), ty::Adt(owner, _) if owner.did() == def.did())
            || matches!(own.kind(), ty::Param(_))
    });
    let imp = candidates.next()?;
    if candidates.next().is_some() || !imp.is_local() {
        return None;
    }
    let own = tcx.type_of(imp).instantiate_identity().skip_normalization();
    let ty::Adt(_, args) = own.kind() else {
        return None;
    };
    let mut seen = HashSet::new();
    args.iter()
        .all(|arg| match arg.kind() {
            ty::GenericArgKind::Lifetime(_) => true,
            ty::GenericArgKind::Type(ty) => {
                matches!(ty.kind(), ty::Param(param) if seen.insert(param.index))
            }
            ty::GenericArgKind::Const(value) => {
                matches!(value.kind(), ty::ConstKind::Param(param) if seen.insert(param.index))
            }
        })
        .then_some(imp)
}

fn split_top<'a>(text: &'a str, separator: &str) -> Vec<&'a str> {
    let (mut depth, mut start, mut parts) = (0usize, 0usize, Vec::new());
    for (index, c) in text.char_indices() {
        match c {
            '<' | '(' | '[' => depth += 1,
            '>' if !text[..index].ends_with('-') => depth = depth.saturating_sub(1),
            ')' | ']' => depth = depth.saturating_sub(1),
            _ => {}
        }
        if depth == 0 && index >= start && text[index..].starts_with(separator) {
            parts.push(text[start..index].trim());
            start = index + separator.len();
        }
    }
    parts.push(text[start..].trim());
    parts.into_iter().filter(|part| !part.is_empty()).collect()
}

fn bounds(declaration: &str) -> (&str, Vec<&str>) {
    match declaration.split_once(':') {
        Some((name, bounds)) => (name.trim(), split_top(bounds, " + ")),
        None => (declaration.trim(), Vec::new()),
    }
}

fn constant_body<'tcx>(program: &Program<'tcx>, id: DefId) -> Code {
    fn value<'tcx>(
        program: &Program<'tcx>,
        check: &TypeckResults<'tcx>,
        expr: &hir::Expr<'tcx>,
    ) -> Code {
        let ty = check.expr_ty(expr);
        match expr.kind {
            E::DropTemps(inner) => value(program, check, inner),
            E::Lit(lit) => match lit.node {
                rustc_ast::LitKind::Int(number, _) if ty.is_integral() && !wide_int(ty) => {
                    Ok(format!("{number}{}", program.types.blood(ty)?))
                }
                rustc_ast::LitKind::Bool(flag) => Ok(flag.to_string()),
                _ => Err("generic associated constant literal".into()),
            },
            E::Path(ref path) => match check.qpath_res(path, expr.hir_id) {
                Res::Def(DefKind::ConstParam, param) => {
                    let generics = program.types.tcx.generics_of(expr.hir_id.owner);
                    let index = generics
                        .param_def_id_to_index(program.types.tcx, param)
                        .ok_or("generic associated constant parameter")?;
                    let name = type_param_name(program.types.tcx.item_name(param), index);
                    Ok(format!("BaConst_{ty}.value<{name}>()"))
                }
                _ => Err("generic associated constant path".into()),
            },
            E::Struct(_, fields, hir::StructTailExpr::None) => {
                let ty::Adt(def, _) = ty.kind() else {
                    return Err("generic associated constant value".into());
                };
                if !def.is_struct() || !def.did().is_local() || program.types.is_partial_view(ty) {
                    return Err("generic associated constant value".into());
                }
                let fields = fields
                    .iter()
                    .map(|field| {
                        Ok(format!(
                            "{}: {}",
                            ident(field.ident.name),
                            value(program, check, field.expr)?
                        ))
                    })
                    .collect::<Result<Vec<_>, String>>()?;
                Ok(format!(
                    "{} {{ {} }}",
                    program.types.blood(ty)?,
                    fields.join(", ")
                ))
            }
            _ => Err("generic associated constant".into()),
        }
    }
    let local = id.as_local().ok_or("imported associated constant")?;
    let tcx = program.types.tcx;
    let body = tcx
        .hir_maybe_body_owned_by(local)
        .ok_or("missing associated constant")?;
    value(program, tcx.typeck(local), body.value)
}

impl<'tcx> Program<'tcx> {
    // A concrete receiver may implement a trait for every ordered T, even
    // when the call only knows T as an associated item. Keep T open on the
    // Blood impl, and give the caller the same bound as the selected method.
    pub(super) fn ordered_predicate_impl(
        &self,
        caller: Key<'tcx>,
        site: ty::TraitRef<'tcx>,
    ) -> Option<(DefId, Key<'tcx>)> {
        let tcx = self.types.tcx;
        let owner = site.def_id;
        if !owner.is_local() || site.args.len() != 2
            || !self.types.encodes_trait_type_parameters(owner)
            || !matches!(site.self_ty().kind(), ty::Adt(def, args)
                if def.did().is_local() && def.is_struct() && args.is_empty())
        {
            return None;
        }
        let item = site.args[1].as_type()?;
        let f = &self.functions[&caller];
        let (_, parameter) = f.nested_projections.get(&item)?;
        let partial_ord = tcx.lang_items().get(crate::LangItem::PartialOrd)?;
        let bound = trait_name(tcx, partial_ord);
        if !f.generics.iter().any(|g| {
            let (head, constraints) = bounds(g);
            head == parameter && constraints.contains(&bound.as_str())
        }) {
            return None;
        }
        let mut methods = tcx.associated_items(owner).in_definition_order();
        let method = methods.next()?;
        if methods.next().is_some() || !method.is_fn()
            || tcx.generics_of(method.def_id).count() != 2
        {
            return None;
        }
        let sig = tcx.fn_sig(method.def_id).instantiate_identity().skip_binder();
        let [receiver, inputs @ ..] = sig.inputs() else { return None };
        if !matches!(receiver.kind(), ty::Ref(_, t, hir::Mutability::Mut) if t.is_param(0))
            || inputs.is_empty() || !inputs.iter().all(|arg|
                matches!(arg.kind(), ty::Ref(_, t, hir::Mutability::Not) if t.is_param(1)))
            || !sig.output().is_bool()
        {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, caller.id);
        let selected = ty::Instance::try_resolve(tcx, env, method.def_id, site.args).ok()??;
        let imp = tcx.impl_of_assoc(selected.def_id())?;
        let template = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
        if !imp.is_local() || template.self_ty() != site.self_ty()
            || !template.args[1].as_type()?.is_param(0)
            || selected.args.len() != 1 || selected.args[0].as_type()? != item
        {
            return None;
        }
        let key = Key::original(selected.def_id());
        let target = self.functions.get(&key)?;
        let name = self.types.blood(template.args.type_at(1)).ok()?;
        let declaration = format!("{name}: {bound}");
        if target.todo.is_some() || target.generics.as_slice() != [declaration] {
            return None;
        }
        let mut operations = self.functions.values().filter(|f| f.todo.is_none())
            .flat_map(|f| &f.operations).filter(|op| op.owner == owner).peekable();
        operations.peek()?;
        if operations.any(|op| op.method != method.def_id || !target.supports_operation(op)) {
            return None;
        }
        Some((imp, key))
    }

    // Everything a call to "key" with these arguments asks of an open local
    // type. An error means the call has no complete witness.
    pub(super) fn generic_witnesses(
        &self,
        caller: Key<'tcx>,
        key: Key<'tcx>,
        args: ty::GenericArgsRef<'tcx>,
        out: &mut GenericImpls,
    ) -> Result<(), String> {
        let tcx = self.types.tcx;
        let mut types = HashMap::new();
        let mut texts = Vec::new();
        let generics = tcx.generics_of(key.id);
        for index in 0..generics.count() {
            let param = generics.param_at(index, tcx);
            let name = type_param_name(param.name, param.index);
            if let Some(ty) = args[index].as_type() {
                texts.push((name.clone(), self.types.blood(ty)?));
                types.insert(name, ty);
                for &(tr, owner) in &self.functions[&key].traits {
                    if owner != param.index {
                        continue;
                    }
                    let Some(imp) = covering_impl(tcx, tr, ty) else {
                        continue;
                    };
                    for item in associated_types(tcx, tr) {
                        let actual = self.open_associated(imp, item, ty)?;
                        let name = projection_name(
                            tcx,
                            crate::types::projection_owner_name(param.name, param.index),
                            item,
                        );
                        texts.push((name.clone(), self.types.blood(actual)?));
                        types.insert(name, actual);
                    }
                }
            } else if let Some(value) = args[index].as_const() {
                texts.push((name, self.types.const_argument(value)?));
            }
        }
        let mut open = Vec::new();
        self.open_bounds(&self.functions[&key].generics, &types, &texts, &mut open)?;
        let held = self.functions[&caller].generics.clone();
        let mut seen = HashSet::new();
        while let Some((tr, ty)) = open.pop() {
            let Some(tr) = tr else {
                self.open_copy(ty, out)?;
                continue;
            };
            if !seen.insert((tr, ty)) {
                continue;
            }
            for (name, bound) in self.generic_impl(tr, ty, &mut open, out)? {
                let present = held.iter().any(|declaration| {
                    let (head, bounds) = bounds(declaration);
                    head == name && bounds.contains(&bound.as_str())
                });
                if !present {
                    return Err(format!("open trait witness needs {name}: {bound}"));
                }
            }
        }
        Ok(())
    }

    // The translated methods of the covering impl, with its arguments.
    pub(super) fn open_methods(
        &self,
        tr: DefId,
        ty: Ty<'tcx>,
    ) -> Vec<(Key<'tcx>, ty::GenericArgsRef<'tcx>)> {
        let tcx = self.types.tcx;
        let Some(imp) = covering_impl(tcx, tr, ty) else {
            return Vec::new();
        };
        let own = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let (ty::Adt(_, formal), ty::Adt(_, actual)) = (own.kind(), ty.kind()) else {
            return Vec::new();
        };
        let Ok(site) = self.open_site(imp, formal, actual) else {
            return Vec::new();
        };
        tcx.associated_items(imp)
            .in_definition_order()
            .map(|item| item.def_id)
            .filter(|&id| {
                self.functions.contains_key(&Key::original(id))
                    && tcx
                        .generics_of(id)
                        .own_params
                        .iter()
                        .all(|param| matches!(param.kind, ty::GenericParamDefKind::Lifetime))
            })
            .map(|id| {
                let regions = tcx
                    .generics_of(id)
                    .own_params
                    .iter()
                    .map(|_| ty::GenericArg::from(tcx.lifetimes.re_erased));
                (
                    Key::original(id),
                    tcx.mk_args_from_iter(site.iter().chain(regions)),
                )
            })
            .collect()
    }

    fn open_associated(&self, imp: DefId, item: DefId, ty: Ty<'tcx>) -> Result<Ty<'tcx>, String> {
        let tcx = self.types.tcx;
        let ty::Adt(_, args) = ty.kind() else {
            return Err("open trait witness type".into());
        };
        let own = tcx
            .impl_item_implementor_ids(imp)
            .get(&item)
            .copied()
            .ok_or("inherited associated type")?;
        let formal = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let ty::Adt(_, formal) = formal.kind() else {
            return Err("open trait witness type".into());
        };
        let site = self.open_site(imp, formal, args)?;
        Ok(tcx.type_of(own).instantiate(tcx, site).skip_normalization())
    }

    // The impl parameters in terms of the arguments of the implementor.
    fn open_site(
        &self,
        imp: DefId,
        formal: ty::GenericArgsRef<'tcx>,
        actual: ty::GenericArgsRef<'tcx>,
    ) -> Result<ty::GenericArgsRef<'tcx>, String> {
        let tcx = self.types.tcx;
        let identity = ty::GenericArgs::identity_for_item(tcx, imp);
        let site = identity
            .iter()
            .map(|param| {
                if param.as_region().is_some() {
                    return Some(tcx.lifetimes.re_erased.into());
                }
                formal
                    .iter()
                    .position(|arg| arg == param)
                    .map(|index| actual[index])
            })
            .collect::<Option<Vec<_>>>()
            .ok_or("unconstrained impl parameter")?;
        Ok(tcx.mk_args(&site))
    }

    fn open_bounds(
        &self,
        generics: &[String],
        types: &HashMap<String, Ty<'tcx>>,
        texts: &[(String, String)],
        open: &mut Vec<(Option<DefId>, Ty<'tcx>)>,
    ) -> Result<(), String> {
        let tcx = self.types.tcx;
        for declaration in generics {
            let (name, bounds) = bounds(declaration);
            let Some(&ty) = types.get(name) else { continue };
            if !matches!(ty.kind(), ty::Adt(..)) || !ty.has_non_region_param() {
                continue;
            }
            for bound in bounds {
                let head = bound.split('<').next().unwrap_or(bound);
                if head == "Copy" {
                    open.push((None, ty));
                    continue;
                }
                if tcx
                    .lang_items()
                    .copy_trait()
                    .is_some_and(|copy| trait_name(tcx, copy) == head)
                {
                    open.push((None, ty));
                    continue;
                }
                let tr = self
                    .functions
                    .values()
                    .flat_map(|f| f.traits.iter().map(|&(id, _)| id))
                    .find(|&id| trait_name(tcx, id) == head)
                    .ok_or_else(|| format!("open trait witness {head}"))?;
                let imp = covering_impl(tcx, tr, ty).ok_or("open trait implementation")?;
                let expected = replace_type_tokens(bound, texts);
                let arguments = self.open_arguments(tr, imp, ty)?;
                let supplied = if arguments.is_empty() {
                    head.to_string()
                } else {
                    format!("{head}<{}>", arguments.join(", "))
                };
                if expected != supplied {
                    return Err("open trait witness arguments".into());
                }
                open.push((Some(tr), ty));
            }
        }
        Ok(())
    }

    fn open_arguments(&self, tr: DefId, imp: DefId, ty: Ty<'tcx>) -> Result<Vec<String>, String> {
        let tcx = self.types.tcx;
        if tcx.generics_of(tr).own_params.iter().any(|param| {
            param.name != kw::SelfUpper && !matches!(param.kind, ty::GenericParamDefKind::Lifetime)
        }) {
            return Err("open trait witness parameters".into());
        }
        associated_types(tcx, tr)
            .into_iter()
            .map(|item| self.types.blood(self.open_associated(imp, item, ty)?))
            .collect()
    }

    fn open_copy(&self, ty: Ty<'tcx>, out: &mut GenericImpls) -> Result<(), String> {
        let tcx = self.types.tcx;
        let ty::Adt(def, args) = ty.kind() else {
            return Err("open copy witness".into());
        };
        let copy = tcx.lang_items().copy_trait().ok_or("missing Copy")?;
        if args.types().next().is_some() || covering_impl(tcx, copy, ty).is_none() {
            return Err("open copy witness".into());
        }
        let own = tcx
            .type_of(def.did())
            .instantiate_identity()
            .skip_normalization();
        out.copies.insert((
            self.open_header(def.did(), &BTreeMap::new())?,
            self.types.blood(own)?,
        ));
        Ok(())
    }

    fn open_header(
        &self,
        id: DefId,
        declared: &BTreeMap<String, BTreeSet<String>>,
    ) -> Result<String, String> {
        let tcx = self.types.tcx;
        let generics = tcx.generics_of(id);
        let mut parts = Vec::new();
        for index in 0..generics.count() {
            let param = generics.param_at(index, tcx);
            if matches!(param.kind, ty::GenericParamDefKind::Lifetime) {
                continue;
            }
            let name = type_param_name(param.name, param.index);
            let mut bounds = declared.get(&name).cloned().unwrap_or_default();
            if matches!(param.kind, ty::GenericParamDefKind::Const { .. }) {
                bounds.insert(self.types.const_param_bound(param.def_id)?);
            }
            parts.push(if bounds.is_empty() {
                name
            } else {
                format!(
                    "{name}: {}",
                    bounds.into_iter().collect::<Vec<_>>().join(" + ")
                )
            });
        }
        Ok(format!("<{}>", parts.join(", ")))
    }

    // Returns the bounds the impl places on the parameters of "ty".
    pub(super) fn generic_impl(
        &self,
        tr: DefId,
        ty: Ty<'tcx>,
        open: &mut Vec<(Option<DefId>, Ty<'tcx>)>,
        out: &mut GenericImpls,
    ) -> Result<Vec<(String, String)>, String> {
        let tcx = self.types.tcx;
        let imp = covering_impl(tcx, tr, ty).ok_or("open trait implementation")?;
        let own = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let implementor = self.types.blood(own)?;
        let associated = associated_types(tcx, tr);
        let arguments = self.open_arguments(tr, imp, own)?;
        let mut operations = BTreeMap::new();
        for operation in self
            .functions
            .values()
            .filter(|f| f.todo.is_none())
            .flat_map(|f| &f.operations)
            .filter(|operation| operation.owner == tr)
        {
            operations.insert(operation.name.as_str(), operation);
        }
        let mut names: Vec<(String, String)> = associated
            .iter()
            .zip(&arguments)
            .map(|(&item, value)| (projection_name(tcx, "Self", item), value.clone()))
            .collect();
        names.push(("BaSelf".into(), implementor.clone()));
        let mut types: HashMap<String, Ty<'tcx>> = HashMap::from([("BaSelf".into(), own)]);
        for &item in &associated {
            types.insert(
                projection_name(tcx, "Self", item),
                self.open_associated(imp, item, own)?,
            );
        }
        let operation_set: BTreeMap<String, Operation<'_>> = operations
            .values()
            .map(|operation| (operation.name.clone(), (*operation).clone()))
            .collect();
        let mut declared = BTreeMap::<String, BTreeSet<String>>::new();
        let mut methods = Vec::new();
        for operation in operations.values() {
            let target = tcx
                .impl_item_implementor_ids(imp)
                .get(&operation.method)
                .copied();
            if target.is_none()
                && (io_write_fmt_trait_default(tcx, operation, &operation_set).is_some()
                    || io_write_all_trait_default(tcx, operation, &operation_set).is_some())
            {
                continue;
            }
            if operation.projection.is_some()
                || operation.witness.is_some()
                || operation.nested_witness.is_some()
                || !operation.byte_buffer_args.is_empty()
                || !operation.method_types.is_empty()
            {
                return Err(format!("open trait operation {}", operation.name));
            }
            let render = |text: &str| {
                concrete_operation_type(text, tcx, &associated, &arguments, &[], &implementor)
            };
            let result = render(&operation.result);
            if operation.constant {
                let body = constant_body(self, target.unwrap_or(operation.method))?;
                methods.push(format!("fn {}() -> {result} {{ {body} }}", operation.name));
                continue;
            }
            let key = Key::original(target.unwrap_or(operation.method));
            let function = self.functions.get(&key).ok_or("open trait method")?;
            if !function.supports_operation(operation) || function.display_fmt {
                return Err(format!("open trait method {}", operation.name));
            }
            let mut values = Vec::new();
            for declaration in &function.generics {
                let (name, own_bounds) = bounds(declaration);
                if let Some((_, value)) = names.iter().find(|(formal, _)| formal == name) {
                    values.push(value.clone());
                } else if target.is_some()
                    && tcx
                        .generics_of(key.id)
                        .own_params
                        .iter()
                        .all(|param| matches!(param.kind, ty::GenericParamDefKind::Lifetime))
                {
                    declared
                        .entry(name.into())
                        .or_default()
                        .extend(own_bounds.into_iter().map(String::from));
                    values.push(name.into());
                } else {
                    return Err(format!("open trait method parameter {name}"));
                }
            }
            self.open_bounds(&function.generics, &types, &names, open)?;
            let inputs =
                operation_input_parts(&operation.declaration).ok_or("open trait method inputs")?;
            let (mut params, mut forward) = (Vec::new(), Vec::new());
            for (index, ((_, ty), (mode, input))) in function.params.iter().zip(&inputs).enumerate()
            {
                let input = render(input);
                if replace_type_tokens(ty, &names) != input {
                    return Err(format!("open trait method input {}", operation.name));
                }
                params.push(format!("{mode}arg{index}: {input}"));
                let pass = if function.effects.mutable.contains(&index) {
                    "mut "
                } else if function.owned.contains(&index) {
                    "move "
                } else {
                    ""
                };
                if pass == "move " && *mode != "move " {
                    return Err(format!("open trait method ownership {}", operation.name));
                }
                forward.push(format!("{pass}arg{index}"));
            }
            let suffix = if values.is_empty() {
                String::new()
            } else {
                format!("<{}>", values.join(", "))
            };
            let call = format!("{}{suffix}({})", function.name, forward.join(", "));
            let body = if operation.fallible || operation.error_value && !function.error_value {
                format!(
                    "match (try {call}) {{ .Ok(baOk) => .Ok(baOk), .Err(baErr) => .Err(baErr.value) }}"
                )
            } else {
                if replace_type_tokens(&function.output, &names) != result
                    && !(function.output.is_empty() && result == "()")
                {
                    return Err(format!("open trait method result {}", operation.name));
                }
                call
            };
            methods.push(format!(
                "fn {}({}) -> {result} {{ {body} }}",
                operation.name,
                params.join(", ")
            ));
        }
        let suffix = if arguments.is_empty() {
            String::new()
        } else {
            format!("<{}>", arguments.join(", "))
        };
        let header = self.open_header(imp, &declared)?;
        let name = trait_name(tcx, tr);
        out.definitions.insert(
            format!("{name} {implementor}"),
            format!(
                "impl{header} {name}{suffix} for {implementor} {{\n    {}\n}}",
                methods.join("\n    ")
            ),
        );
        // A concrete implementor has no open caller argument on which to
        // restate the impl bounds. Rust has already typechecked that this
        // instantiation satisfies them.
        if !ty.has_non_region_param() {
            return Ok(Vec::new());
        }
        // Restate the bounds for the arguments used by the caller.
        let (ty::Adt(_, formal), ty::Adt(_, actual)) = (own.kind(), ty.kind()) else {
            return Err("open trait witness type".into());
        };
        let mut renamed = Vec::new();
        for (from, to) in formal.iter().zip(actual.iter()) {
            if let (Some(from), Some(to)) = (from.as_type(), to.as_type()) {
                renamed.push((self.types.blood(from)?, self.types.blood(to)?));
            } else if let (Some(from), Some(to)) = (from.as_const(), to.as_const()) {
                renamed.push((
                    self.types.const_argument(from)?,
                    self.types.const_argument(to)?,
                ));
            }
        }
        Ok(declared
            .into_iter()
            .flat_map(|(name, bounds)| bounds.into_iter().map(move |bound| (name.clone(), bound)))
            .map(|(name, bound)| {
                (
                    replace_type_tokens(&name, &renamed),
                    replace_type_tokens(&bound, &renamed),
                )
            })
            .collect())
    }
}
