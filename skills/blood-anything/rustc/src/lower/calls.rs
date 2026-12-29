use super::*;
use crate::LangItem;
use crate::program::strip_trivial_hir;
use hir::def::DefKind;
use rustc_middle::ty::TypeVisitableExt;
use rustc_span::sym;

#[derive(PartialEq)]
enum ClosureForm {
    Bare,
    Typed,
    TupleFold,
    SliceSnapshot,
}

struct MutableArrayConversion<'tcx> {
    base: &'tcx Expr<'tcx>,
    start: Option<&'tcx Expr<'tcx>>,
    end: Option<&'tcx Expr<'tcx>>,
    count: u64,
    whole_vec: bool,
}

fn structural_trait_implementation<'tcx>(tcx: TyCtxt<'tcx>, tr: DefId, ty: Ty<'tcx>) -> bool {
    let default = tcx.crate_name(tr.krate).as_str() == "core"
        && matches!(
            tcx.def_path_str(tr).as_str(),
            "core::default::Default" | "std::default::Default"
        );
    default
        && matches!(ty.kind(), ty::Adt(def, _)
            if tcx.is_lang_item(def.did(), crate::LangItem::Option))
}

pub(super) fn projected_receiver_bound<'tcx>(tcx: TyCtxt<'tcx>, arg: Ty<'tcx>, tr: DefId) -> bool {
    matches!(arg.kind(), ty::Alias(_, alias) if alias.args.len() > 1)
        && tcx.generics_of(tr).count() == 1
        && projection_has_trait(tcx, arg, tr)
        && matches!(crate::types::associated_types(tcx, tr).as_slice(),
            [item] if tcx.parent(*item) == tr)
}

fn projection_has_trait<'tcx>(tcx: TyCtxt<'tcx>, ty: Ty<'tcx>, tr: DefId) -> bool {
    let ty::Alias(_, alias) = ty.kind() else {
        return false;
    };
    let ty::AliasTyKind::Projection { def_id } = alias.kind else {
        return false;
    };
    tcx.explicit_item_bounds(def_id)
        .iter_instantiated_copied(tcx, alias.args)
        .any(|clause| {
            let (clause, _) = clause.skip_norm_wip();
            clause.as_trait_clause().is_some_and(|bound| {
                let bound = bound.skip_binder();
                bound.def_id() == tr
            })
        })
}

fn implemented_trait(tcx: TyCtxt<'_>, id: DefId) -> Option<DefId> {
    tcx.trait_of_assoc(id).or_else(|| {
        let imp = tcx.impl_of_assoc(id)?;
        if !matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true }) {
            return None;
        }
        Some(tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization().def_id)
    })
}

fn param_substitution<'tcx>(pattern: Ty<'tcx>, actual: Ty<'tcx>, index: u32) -> Option<Ty<'tcx>> {
    if let ty::Param(param) = pattern.kind() {
        return (param.index == index).then_some(actual);
    }
    match (pattern.kind(), actual.kind()) {
        (ty::Ref(_, pattern_inner, _), ty::Ref(_, actual_inner, _)) => {
            param_substitution(*pattern_inner, *actual_inner, index)
        }
        (ty::Array(pattern_inner, _), ty::Array(actual_inner, _))
        | (ty::Slice(pattern_inner), ty::Slice(actual_inner)) => {
            param_substitution(*pattern_inner, *actual_inner, index)
        }
        (ty::Tuple(pattern_fields), ty::Tuple(actual_fields))
            if pattern_fields.len() == actual_fields.len() =>
        {
            pattern_fields
                .iter()
                .zip(actual_fields.iter())
                .find_map(|(pattern, actual)| param_substitution(pattern, actual, index))
        }
        (ty::Adt(pattern_def, pattern_args), ty::Adt(actual_def, actual_args))
            if pattern_def == actual_def =>
        {
            pattern_args
                .types()
                .zip(actual_args.types())
                .find_map(|(pattern, actual)| param_substitution(pattern, actual, index))
        }
        _ => None,
    }
}

fn generic_base(declaration: &str) -> &str {
    declaration.split(':').next().unwrap_or("").trim()
}

impl<'tcx> Lower<'_, 'tcx> {
    fn ordered_pair(
        &mut self,
        e: &'tcx Expr<'tcx>,
        name: &str,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty = self.check.expr_ty(left).peel_refs();
        let generic = matches!(ty.kind(), ty::Param(p)
            if self.program.functions[&self.key].ordered.contains(&p.index));
        let text_cmp = name == "cmp" && ty.is_str();
        if !(ty.is_integral() || ty.is_char() || ty.is_bool() || generic || text_cmp)
            || self.check.expr_ty(right).peel_refs() != ty
            || (name != "cmp" && self.check.expr_ty(e) != ty)
        {
            return Err("unsupported ordering operands".into());
        }
        let mapped = self.ty(ty)?;
        let suffix = e.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baLeft{suffix}"));
        let y = self.unique_local(format!("baRight{suffix}"));
        let result = match name {
            "min" => format!("if {x} <= {y} {{ {x} }} else {{ {y} }}"),
            "max" => format!("if {x} > {y} {{ {x} }} else {{ {y} }}"),
            "cmp" => {
                let order = self.ty(self.check.expr_ty(e))?;
                crate::program::ordering_expression(&x, &y, &order)
            }
            _ => return Err("unsupported ordering method".into()),
        };
        Ok(block(&[
            format!("let {x}: {mapped} = {}", self.expr(left)?),
            format!("let {y}: {mapped} = {}", self.expr(right)?),
            result,
        ]))
    }

    fn partial_ordering_expression(
        left: &str,
        ty: Ty<'tcx>,
        right: &str,
        output: &str,
        ordering: &str,
        equal_tail: String,
    ) -> Code {
        let ty = ty.peel_refs();
        if let ty::Tuple(fields) = ty.kind() {
            let mut rest = equal_tail;
            for index in (0..fields.len()).rev() {
                let member = if fields.len() == 1 { "field0".into() } else { index.to_string() };
                rest = Self::partial_ordering_expression(
                    &format!("({left}).{member}"),
                    fields[index],
                    &format!("({right}).{member}"),
                    output,
                    ordering,
                    rest,
                )?;
            }
            return Ok(rest);
        }
        let scalar = (ty.is_integral() && !wide_int(ty))
            || ty.is_char()
            || ty.is_bool()
            || ty.is_floating_point()
            || ty.is_str();
        if !scalar {
            return Err("unsupported partial ordering operands".into());
        }
        Ok(format!(
            "if {left} < {right} {{ {output}.Some({ordering}.Less) }} else if {left} > {right} {{ {output}.Some({ordering}.Greater) }} else if {left} == {right} {{ {equal_tail} }} else {{ {output}.None }}"
        ))
    }

    // `PartialOrd::partial_cmp` on scalars, text and tuples composed of those
    // values. Tuple ordering is lexicographic; the chained scalar tests also
    // preserve the exact short-circuiting unordered case for NaN.
    pub(super) fn partial_ordered_pair(
        &mut self,
        e: &'tcx Expr<'tcx>,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty = self.check.expr_ty(left).peel_refs();
        if self.check.expr_ty(right).peel_refs() != ty {
            return Err("unsupported partial ordering operands".into());
        }
        let output_ty = self.check.expr_ty(e);
        let ty::Adt(_, output_args) = output_ty.kind() else {
            return Err("partial ordering output".into());
        };
        let ordering = self.ty(output_args.type_at(0))?;
        let output = self.ty(output_ty)?;
        let mapped = self.ty(ty)?;
        let suffix = e.hir_id.local_id.as_u32();
        let x = self.unique_local(format!("baPleft{suffix}"));
        let y = self.unique_local(format!("baPright{suffix}"));
        let equal = format!("{output}.Some({ordering}.Equal)");
        let comparison = Self::partial_ordering_expression(&x, ty, &y, &output, &ordering, equal)?;
        Ok(block(&[
            format!("let {x}: {mapped} = {}", self.expr(left)?),
            format!("let {y}: {mapped} = {}", self.expr(right)?),
            comparison,
        ]))
    }

    pub(super) fn bit_transmute(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>, Ty<'tcx>)> {
        let E::Call(fun, [arg]) = e.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !self.tcx.is_intrinsic(id, sym::transmute) {
            return None;
        }
        let source = self.check.expr_ty(arg);
        let dest = self.check.expr_ty(e);
        let float_pair = matches!(
            (source.kind(), dest.kind()),
            (ty::Uint(ty::UintTy::U32), ty::Float(ty::FloatTy::F32))
                | (ty::Float(ty::FloatTy::F32), ty::Uint(ty::UintTy::U32))
                | (ty::Uint(ty::UintTy::U64), ty::Float(ty::FloatTy::F64))
                | (ty::Float(ty::FloatTy::F64), ty::Uint(ty::UintTy::U64))
        );
        // rustc already proved equal sizes. Integral transmutes are therefore
        // same-width integer rewrites, exactly like scalar casts.
        let integer_pair = source.is_integral() && dest.is_integral();
        let integer_enum_pair = source.is_usize()
            && dest.ty_adt_def().is_some_and(|def| {
                def.is_enum()
                    && !def.variants().is_empty()
                    && def.all_fields().next().is_none()
                    && def.repr().int == Some(rustc_abi::IntegerType::Pointer(false))
            });
        (float_pair || integer_pair || integer_enum_pair).then_some((arg, source, dest))
    }

    pub(super) fn direct_volatile_read(&self, e: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        let E::Call(fun, [arg]) = e.kind else {
            return None;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return None;
        };
        if !matches!(
            self.tcx.def_path_str(id).as_str(),
            "core::ptr::read_volatile" | "std::ptr::read_volatile"
        ) {
            return None;
        }
        let E::AddrOf(_, _, place) = arg.kind else {
            return None;
        };
        let mut place = place;
        while let E::Use(inner, _) | E::DropTemps(inner) = place.kind {
            place = inner;
        }
        // A borrowed operation is a fresh temporary that nothing else can write.
        let private = match place.kind {
            E::Path(ref path) => {
                matches!(self.check.qpath_res(path, place.hir_id), Res::Local(_))
            }
            E::Binary(..)
            | E::Cast(..)
            | E::Lit(_)
            | E::Call(..)
            | E::MethodCall(..)
            | E::If(..) => true,
            E::Unary(op, _) => op != UnOp::Deref,
            _ => false,
        };
        let ty = self.check.expr_ty(place);
        if !private || !(ty.is_numeric() || ty.is_bool() || ty.is_char()) {
            return None;
        }
        Some(place)
    }

    pub(super) fn inherent_string_method(&self, id: DefId) -> bool {
        self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                self.tcx
                    .type_of(imp)
                    .skip_binder()
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String))
            })
    }

    pub(super) fn inherent_slice_method(&self, id: DefId, names: &[&str]) -> bool {
        crate::program::inherent_slice_method(self.tcx, id, names)
    }

    fn text_join_owner(&self, id: DefId) -> Option<Ty<'tcx>> {
        let tcx = self.tcx;
        if id.is_local()
            || !matches!(tcx.opt_item_name(id)?.as_str(), "join" | "concat")
            || !matches!(tcx.crate_name(id.krate).as_str(), "alloc" | "std")
            || tcx.trait_of_assoc(id).is_some()
        {
            return None;
        }
        let owner = tcx.type_of(tcx.impl_of_assoc(id)?).instantiate_identity();
        Some(owner.skip_normalization())
    }

    // Both method syntax and <[T]>::join/concat resolve to the inherent
    // slice methods in alloc. Avoid treating a similarly named trait as one.
    fn text_or_path_call(
        &mut self,
        call: &'tcx Expr<'tcx>,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Option<Code> {
        if args.is_empty()
            && !id.is_local()
            && let Some(name) = self.tcx.opt_item_name(id)
            && matches!(name.as_str(), "new" | "as_path" | "to_path_buf" | "exists" | "is_dir" | "is_file" | "is_absolute" | "is_relative" | "extension" | "to_str")
            && self.tcx.trait_of_assoc(id).is_none()
            && let Some(owner) = self.tcx.impl_of_assoc(id)
            && let Some(def) = self.tcx.type_of(owner).skip_binder().ty_adt_def()
            && match name.as_str() {
                "as_path" => crate::types::is_std_path_buf(self.tcx, def.did()),
                "to_str" => crate::types::is_unix_os_str(self.tcx, def.did()),
                _ => crate::types::is_std_path(self.tcx, def.did()),
            }
        {
            if name.as_str() == "new" {
                return Some(self.path_from_text(call, receiver));
            }
            let source = self.check.expr_ty(receiver).peel_refs().ty_adt_def()?;
            if source != def && (name.as_str() == "to_str" || !crate::types::is_std_path_buf(self.tcx, source.did())) {
                return Some(Err("custom Path coercion".into()));
            }
            if name.as_str() == "to_str" {
                return Some(self.expr(receiver).map(|base| format!(
                    "match (try std.text.from_utf8_slice(({base}).encoded[..])) {{ .Ok(text) => Option<str>.Some(text.clone()), .Err(_) => Option<str>.None }}"
                )));
            }
            if name.as_str() == "extension" {
                let ty::Adt(_, args) = self.check.expr_ty(call).kind() else { return None };
                let item = args.type_at(0).peel_refs();
                if !crate::types::is_unix_os_str(self.tcx, item.ty_adt_def()?.did()) {
                    return Some(Err("non-Unix path extension".into()));
                }
                self.helper("baUnixPathExtension");
                return Some((|| {
                    let dest = self.ty(item)?;
                    let base = self.expr(receiver)?;
                    Ok(format!(
                        "match move baUnixPathExtension(({base}).encoded[..]) {{ .Some(bytes) => Option<{dest}>.Some({dest} {{ encoded: move bytes }}), .None => Option<{dest}>.None }}"
                    ))
                })());
            }
            if matches!(name.as_str(), "is_absolute" | "is_relative") {
                if !self.tcx.sess.target.options.families.iter().any(|family| family == "unix") {
                    return Some(Err("non-Unix path root".into()));
                }
                let held = self.unique_local("baRootPath".into());
                let negate = if name.as_str() == "is_relative" { "!" } else { "" };
                return Some(self.expr(receiver).map(|base| block(&[
                    format!("let {held} = {base}"),
                    format!("{negate}(!{held}.encoded.is_empty() && {held}.encoded[0] == 47u8)"),
                ])));
            }
            if matches!(name.as_str(), "exists" | "is_dir" | "is_file") {
                self.program.types.witness_declarations.borrow_mut().insert(
                    "BaPathMetadata".into(),
                    "pub service BaPathMetadata {\n    fn exists(path: [u8]) -> bool;\n    fn is_dir(path: [u8]) -> bool;\n    fn is_file(path: [u8]) -> bool;\n}".into(),
                );
                self.effects.needs.insert("BaPathMetadata".into());
                return Some(self.expr(receiver).map(|base| {
                    format!("BaPathMetadata.{name}(({base}).encoded[..])")
                }));
            }
            // Both snapshots store platform bytes. Only the nominal type changes.
            return Some((|| {
                let dest = self.ty(self.check.expr_ty(call).peel_refs())?;
                let base = self.expr(receiver)?;
                Ok(format!("{dest} {{ encoded: ({base}).encoded.clone() }}"))
            })());
        }
        // Unix Path and PathBuf snapshots contain the original OsStr bytes.
        // Cow's variant is observable even if decoding produces the same text.
        if args.is_empty()
            && !id.is_local()
            && self.tcx.opt_item_name(id)?.as_str() == "to_string_lossy"
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.sess.target.options.families.iter().any(|family| family == "unix")
            && let Some(owner) = self.tcx.impl_of_assoc(id)
            && let Some(path) = self.tcx.type_of(owner).skip_binder().ty_adt_def()
            && crate::types::is_std_path(self.tcx, path.did())
            && crate::types::cow_str(self.tcx, self.check.expr_ty(call))
        {
            let source = self.check.expr_ty(receiver).peel_refs().ty_adt_def()?;
            if source != path && !crate::types::is_std_path_buf(self.tcx, source.did()) {
                return Some(Err("custom Path coercion".into()));
            }
            self.helper("baLossyText");
            return Some(self.ty(self.check.expr_ty(call)).and_then(|_| {
                self.expr(receiver).map(|base| format!("baLossyText(({base}).encoded[..])"))
            }));
        }
        let owner = self.text_join_owner(id)?;
        let sep = match (self.tcx.item_name(id).as_str(), args) {
            ("join", [sep]) => Some(sep),
            ("concat", []) => None,
            _ => return None,
        };
        if let Some(part) = sep
            && owner.ty_adt_def().is_some_and(|def| crate::types::is_std_path(self.tcx, def.did()))
            && self.tcx.sess.target.options.families.iter().any(|family| family == "unix")
        {
            return Some(self.unix_path_join(call, receiver, part));
        }
        if !owner.is_slice() {
            return Some(Err("join receiver".into()));
        }
        Some(self.join_text(call, receiver, sep))
    }

    // The standard AsRef<OsStr> for str and String preserves UTF-8 bytes.
    fn path_from_text(&mut self, call: &Expr<'tcx>, value: &'tcx Expr<'tcx>) -> Code {
        let source = self.check.expr_ty(value).peel_refs();
        if source.ty_adt_def().is_some_and(|d| crate::types::is_unix_os_str(self.tcx, d.did())
            || crate::types::is_unix_os_string(self.tcx, d.did()))
        {
            let dest = self.ty(self.check.expr_ty(call).peel_refs())?;
            let base = self.expr(value)?;
            return Ok(format!("{dest} {{ encoded: ({base}).encoded.clone() }}"));
        }
        if !source.is_str() && !source.ty_adt_def().is_some_and(|d| {
            self.tcx.is_lang_item(d.did(), LangItem::String)
        }) {
            return Err("custom OsStr conversion".into());
        }
        let dest = self.ty(self.check.expr_ty(call).peel_refs())?;
        let text = self.expr(value)?;
        let held = self.unique_local("baPathText".into());
        let bytes = self.unique_local("baPathBytes".into());
        Ok(block(&[
            format!("let {held}: str = {text}"),
            format!("let {bytes}: [u8] = {held}"),
            format!("{dest} {{ encoded: {bytes}.to_vec() }}"),
        ]))
    }

    // AsRef<Path> for the standard path and string types forwards the
    // original bytes. A user implementation can run arbitrary code.
    fn file_path_bytes(
        &mut self,
        path: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Code {
        let tcx = self.tcx;
        let ty = self.check.expr_ty(path).peel_refs();
        let text = ty.is_str() || ty.ty_adt_def().is_some_and(|def| {
            tcx.is_lang_item(def.did(), LangItem::String)
        });
        if !text && !ty.ty_adt_def().is_some_and(|def| {
            crate::types::is_std_path(tcx, def.did())
                || crate::types::is_std_path_buf(tcx, def.did())
        }) {
            return Err("custom file path conversion".into());
        }
        let index = path.hir_id.local_id.as_u32();
        let held = self.unique_local(format!("baFilePath{index}"));
        let bytes = self.unique_local(format!("baFileBytes{index}"));
        let source = self.expr(path)?;
        let suffix = if text { "" } else { ".encoded" };
        lines.push(format!("let {held} = {source}"));
        lines.push(format!("let {bytes}: [u8] = {held}{suffix}"));
        Ok(bytes)
    }

    fn filesystem_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        path: &'tcx Expr<'tcx>,
        second: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        let tcx = self.tcx;
        self.ty(self.check.expr_ty(e))?;
        let method = tcx.item_name(id);
        let (service, declaration) = match method.as_str() {
            "remove_dir" | "remove_file" => (
                "BaPathRemove",
                "pub service BaPathRemove {\n    fn remove_file(path: [u8]) -> std.Result<(), BaIoError>;\n    fn remove_dir(path: [u8]) -> std.Result<(), BaIoError>;\n}",
            ),
            "rename" => (
                "BaPathRename",
                "pub service BaPathRename {\n    fn rename(source: [u8], destination: [u8]) -> std.Result<(), BaIoError>;\n}",
            ),
            "copy" => (
                "BaFileCopy",
                "pub service BaFileCopy {\n    fn copy(source: [u8], destination: [u8]) -> std.Result<u64, BaIoError>;\n}",
            ),
            "write" => (
                "BaFileWrite",
                "pub service BaFileWrite {\n    fn write(path: [u8], contents: [u8]) -> std.Result<(), BaIoError>;\n}",
            ),
            "create_dir" | "create_dir_all" => (
                "BaDirectoryCreate",
                "pub service BaDirectoryCreate {\n    fn create_dir(path: [u8]) -> std.Result<(), BaIoError>;\n    fn create_dir_all(path: [u8]) -> std.Result<(), BaIoError>;\n}",
            ),
            _ => (
                "BaFileRead",
                "pub service BaFileRead {\n    fn read(path: [u8]) -> std.Result<Vec<u8>, BaIoError>;\n    fn read_to_string(path: [u8]) -> std.Result<str, BaIoError>;\n}",
            ),
        };
        self.program.types.witness_declarations.borrow_mut().insert(service.into(), declaration.into());
        self.effects.needs.insert(service.into());
        self.std_results.insert(e.hir_id);
        let mut lines = vec![];
        let mut args = self.file_path_bytes(path, &mut lines)?;
        if let Some(destination) = second && matches!(method.as_str(), "rename" | "copy") {
            let dest = self.file_path_bytes(destination, &mut lines)?;
            args = format!("{args}, {dest}");
        } else if let Some(contents) = second {
            let ty = self.check.expr_ty(contents).peel_refs();
            let supported = match ty.kind() {
                ty::Str => true,
                ty::Slice(elem) | ty::Array(elem, _) => *elem == tcx.types.u8,
                ty::Adt(def, params) if tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    params.type_at(0) == tcx.types.u8
                }
                ty::Adt(def, _) => tcx.is_lang_item(def.did(), LangItem::String),
                _ => false,
            };
            if !supported {
                return Err("custom file contents conversion".into());
            }
            let data = self.unique_local("baContents".into());
            let payload = self.unique_local("baPayload".into());
            let value = self.expr(contents)?;
            lines.push(format!("let {data} = {value}"));
            lines.push(format!("let {payload}: [u8] = {data}"));
            args = format!("{args}, {payload}");
        }
        lines.push(format!("{service}.{method}({args})"));
        Ok(block(&lines))
    }

    // Unix Path::join is a byte operation. An absolute suffix replaces the
    // base and even an empty relative suffix may add a trailing slash.
    fn unix_path_join(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        part: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty = self.check.expr_ty_adjusted(part).peel_refs();
        let text = ty.is_str() || ty.ty_adt_def()
            .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String));
        if !text && !ty.ty_adt_def().is_some_and(|def| {
            crate::types::is_std_path(self.tcx, def.did())
                || crate::types::is_std_path_buf(self.tcx, def.did())
        }) {
            return Err("custom path conversion".into());
        }
        let out = self.ty(self.check.expr_ty(call))?;
        let helper = "baUnixPathJoin";
        if self.unique_local(helper.into()) != helper {
            return Err("path join helper name collision".into());
        }
        self.helper(helper);
        let base = self.expr(receiver)?;
        let arg = self.expr(part)?;
        let dir = self.unique_local("baPathBase".into());
        let input = self.unique_local("baPathPart".into());
        let bytes = self.unique_local("baPathSuffix".into());
        let suffix = if text { input.clone() } else { format!("{input}.encoded") };
        // Anchor a formatted suffix before borrowing its bytes. Materialize
        // the receiver first, including when it is an earlier join result.
        Ok(format!(
            "{{\nlet {dir} = ({base}).encoded.clone()\nlet {input} = {arg}\nlet {bytes}: [u8] = {suffix}\n{out} {{ encoded: {helper}({dir}, {bytes}) }}\n}}"
        ))
    }

    fn is_join_receiver(&self, key: hir::HirId) -> bool {
        let Some((_, hir::Node::Expr(parent))) = self.tcx.hir_parent_iter(key).next() else {
            return false;
        };
        let id = match parent.kind {
            E::MethodCall(_, recv, ..) if recv.hir_id == key => {
                self.check.type_dependent_def_id(parent.hir_id)
            }
            E::Call(fun, [recv, ..])
                if recv.hir_id == key
                    && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() =>
            {
                Some(id)
            }
            _ => None,
        };
        id.and_then(|id| self.text_join_owner(id))
            .is_some_and(|owner| owner.is_slice())
    }

    // Keep the slice as a real local view. Inlining the initializer into
    // later joins would repeat bounds checks and reorder their effects.
    pub(super) fn stored_join_view(
        &mut self,
        scope: &'tcx hir::Block<'tcx>,
        key: hir::HirId,
        init: &'tcx Expr<'tcx>,
    ) -> Option<Code> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = init.kind else {
            return None;
        };
        if !matches!(place.kind, E::Index(..)) || !self.check.expr_ty(place).is_slice() {
            return None;
        }
        let item = self.join_element(place)?;
        if !self.join_text_type(item.peel_refs()) {
            return None;
        }

        struct Uses<'a, 'b, 'tcx> {
            lower: &'a Lower<'b, 'tcx>,
            key: hir::HirId,
            joined: bool,
            other: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Uses<'_, '_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                let lower = self.lower;
                if let E::Closure(c) = e.kind {
                    self.other |= lower.tcx.closure_captures(c.def_id).iter()
                        .any(|capture| capture.get_root_variable() == self.key);
                }
                if let E::Path(ref path) = e.kind
                    && lower.check.qpath_res(path, e.hir_id) == Res::Local(self.key)
                {
                    let join = lower.is_join_receiver(e.hir_id);
                    self.joined |= join;
                    self.other |= !join;
                }
                if !self.other {
                    intravisit::walk_expr(self, e);
                }
            }
        }
        let mut uses = Uses {
            lower: self,
            key,
            joined: false,
            other: false,
        };
        intravisit::Visitor::visit_block(&mut uses, scope);
        (uses.joined && !uses.other).then(|| self.join_parts(place, item))
    }

    fn join_element(&self, expr: &'tcx Expr<'tcx>) -> Option<Ty<'tcx>> {
        match self.check.expr_ty(expr).peel_refs().kind() {
            ty::Slice(inner) | ty::Array(inner, _) => Some(*inner),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                Some(args.type_at(0))
            }
            ty::Adt(def, args) if def.is_box() && self.program.types.global_allocator(args) => {
                match args.type_at(0).kind() {
                    ty::Slice(inner) => Some(*inner),
                    ty::Array(inner, _) if self.box_copy_adjustment(expr) => Some(*inner),
                    ty::Adt(vec, params)
                        if self.tcx.is_diagnostic_item(sym::Vec, vec.did())
                            && self.box_copy_adjustment(expr) =>
                    {
                        Some(params.type_at(0))
                    }
                    _ => None,
                }
            }
            _ => None,
        }
    }

    // The overloaded step after Box::deref must be Vec's own slice view.
    // Other Deref implementations may choose different contents.
    pub(super) fn boxed_vec_join_receiver(&self, expr: &'tcx Expr<'tcx>) -> bool {
        let ty = self.check.expr_ty(expr).peel_refs();
        let Some(inner) = self.program.types.boxed_value(ty) else {
            return false;
        };
        inner.ty_adt_def().is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
            && self.box_copy_adjustment(expr)
            && self.is_join_receiver(expr.hir_id)
    }

    fn vec_as_slice_for_join(&self, id: DefId, base: &'tcx Expr<'tcx>) -> bool {
        let tcx = self.tcx;
        !id.is_local()
            && tcx.opt_item_name(id).is_some_and(|n| n.as_str() == "as_slice")
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                let owner = tcx.type_of(imp).instantiate_identity().skip_normalization();
                owner.ty_adt_def().is_some_and(|def| {
                    tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.check.expr_ty(base).peel_refs().ty_adt_def() == Some(def)
                })
            })
    }

    fn join_inclusive_range(
        &mut self,
        base: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
        item: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let (start, end) = match index.kind {
            E::Call(fun, [lo, hi])
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.is_lang_item(id, LangItem::RangeInclusiveNew) =>
            {
                (Some((fun, lo)), hi)
            }
            E::Struct(_, [end], hir::StructTailExpr::None)
                if let ty::Adt(def, _) = self.check.expr_ty(index).kind()
                    && self.tcx.is_lang_item(def.did(), LangItem::RangeToInclusive) =>
            {
                (None, end.expr)
            }
            _ => return Ok(None),
        };
        let source = self.join_parts(base, item)?;
        let start = match start {
            Some((fun, lo)) if matches!(fun.kind, E::Path(_)) => self.slice_bound(lo)?,
            Some((fun, lo)) => self.with_callee(fun, |lower| {
                // Literals inside a computed callee's block need a typed slot.
                let bound = lower.unique_local(format!("baBound{}", lo.hir_id.local_id.as_u32()));
                Ok(block(&[format!("let {bound}: u64 = {}", lower.expr(lo)?), bound]))
            })?,
            None => String::new(),
        };
        // Rust rejects usize::MAX even if adding one would wrap to zero.
        let bound = self.unique_local(format!("baJoinEnd{}", end.hir_id.local_id.as_u32()));
        let max = u64::MAX >> (64 - self.tcx.data_layout.pointer_size().bits());
        let exclusive = block(&[
            format!("let {bound}: u64 = {}", self.expr(end)?),
            format!("assert {bound} < {max}u64"),
            format!("{bound} + 1u64"),
        ]);
        Ok(Some(format!("{source}[{start}..{exclusive}]")))
    }

    // Only a shared view is needed for the call. Keep that property through
    // nested ranges of non-Copy Strings and Vec::as_slice.
    fn join_parts(&mut self, mut receiver: &'tcx Expr<'tcx>, item: Ty<'tcx>) -> Code {
        if self.box_copy_adjustment(receiver) {
            // A direct slice argument would make Blood infer Box<[str]>
            // for get(). Project the view after resolving the sized payload.
            return Ok(format!("{}[..]", self.expr(receiver)?));
        }
        while let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner) = receiver.kind {
            receiver = inner;
        }
        match receiver.kind {
            E::Index(base, index, _) if self.join_element(base) == Some(item) => {
                if let Some(view) = self.join_inclusive_range(base, index, item)? {
                    return Ok(view);
                }
                if matches!(index.kind, E::Struct(..)) && self.partial_range(index) {
                    let source = self.join_parts(base, item)?;
                    return self.slice_range_expr(base, index, source);
                }
                self.expr(receiver)
            }
            E::MethodCall(_, base, [], _)
                if let Some(id) = self.check.type_dependent_def_id(receiver.hir_id)
                    && self.vec_as_slice_for_join(id, base) =>
            {
                self.expr(base)
            }
            E::Call(fun, [base])
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.vec_as_slice_for_join(id, base) =>
            {
                self.with_callee(fun, |lower| lower.expr(base))
            }
            _ => self.expr(receiver),
        }
    }

    // Require the default method itself, not an implementation override,
    // an inherent method, or an unresolved trait call.
    pub(super) fn itertools_default(&self, call: &Expr<'tcx>, method: DefId) -> bool {
        let tcx = self.tcx;
        !method.is_local()
            && tcx.trait_of_assoc(method)
                .is_some_and(|owner| tcx.def_path_str(owner) == "itertools::Itertools")
            && matches!(
                ty::Instance::try_resolve(
                    tcx,
                    ty::TypingEnv::post_analysis(tcx, self.id),
                    method,
                    self.check.node_args(call.hir_id),
                ),
                Ok(Some(instance)) if instance.def_id() == method
            )
    }

    fn join_text_type(&self, ty: Ty<'tcx>) -> bool {
        match ty.kind() {
            ty::Str => true,
            ty::Adt(def, args) if def.is_box() && self.program.types.global_allocator(args) => {
                args.type_at(0).is_str()
            }
            ty::Adt(def, _) => self.tcx.is_lang_item(def.did(), LangItem::String),
            _ => false,
        }
    }

    fn sequence_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let element = match ty.peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(def, args)
                if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && self.program.types.global_allocator(args) =>
            {
                args.type_at(0)
            }
            _ => return None,
        };
        Some(element)
    }

    pub(super) fn scalar_sequence_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        let element = self.sequence_element(ty)?;
        (element.is_numeric() && !wide_int(element) || element.is_bool() || element.is_char())
            .then_some(element)
    }

    // join/concat over sequences of scalar Copy elements clones each element
    // exactly once, in receiver order, with the separator between parts.
    // Indexing keeps the input sequences shared, so no container is moved.
    fn join_sequence(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        sep: Option<&'tcx Expr<'tcx>>,
        item: Ty<'tcx>,
        element: Ty<'tcx>,
    ) -> Code {
        let ty::Adt(out_def, out_args) = self.check.expr_ty(call).kind() else {
            return Err("join output".into());
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, out_def.did())
            || !self.program.types.global_allocator(out_args)
            || out_args.type_at(0) != element
        {
            return Err("join output".into());
        }
        let scalar_separator = sep.is_some_and(|sep| {
            self.check.expr_ty(sep).peel_refs() == element
        });
        if let Some(sep) = sep
            && !scalar_separator
            && self.scalar_sequence_element(self.check.expr_ty(sep)) != Some(element)
        {
            return Err("join separator".into());
        }
        let suffix = call.hir_id.local_id.as_u32();
        let parts = self.unique_local(format!("baJoinParts{suffix}"));
        let separator = self.unique_local(format!("baJoinSeparator{suffix}"));
        let out = self.unique_local(format!("baJoinOut{suffix}"));
        let at = self.unique_local(format!("baJoinAt{suffix}"));
        let part_at = self.unique_local(format!("baJoinPartAt{suffix}"));
        let sep_at = self.unique_local(format!("baJoinSepAt{suffix}"));
        let total = self.unique_local(format!("baJoinTotal{suffix}"));
        let total_at = self.unique_local(format!("baJoinTotalAt{suffix}"));
        let element_ty = self.ty(element)?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let Ok(layout) = self.tcx.layout_of(env.as_query_input(element)) else {
            return Err("join element layout".into());
        };
        let pointer_bits = self.tcx.data_layout.pointer_size().bits();
        let isize_max = u64::MAX >> (65 - pointer_bits);
        let size = layout.size.bytes();
        if size == 0 {
            return Err("join element layout".into());
        }
        let max_len = isize_max / size;
        let mut lines = vec![format!("let {parts} = {}", self.join_parts(receiver, item)?)];
        if let Some(sep) = sep {
            if scalar_separator {
                lines.push(format!(
                    "let {separator}: {element_ty} = {}",
                    self.expr(sep)?
                ));
            } else {
                lines.push(format!("let {separator} = {}", self.expr(sep)?));
            }
        }
        // Capacity overflow is part of the observable vector contract. The
        // scalar data itself is inert, so this cheap length pass preserves the
        // panic without cloning or allocating huge inputs.
        lines.push(format!("let {total}: u64 = 0"));
        lines.push(format!("let {total_at}: u64 = 0"));
        let mut total_steps = vec![
            format!("assert {parts}[{total_at}].len() <= {max_len}u64 - {total}"),
            format!("{total} += {parts}[{total_at}].len()"),
        ];
        if sep.is_some() {
            let separator_steps = if scalar_separator {
                vec![
                    format!("assert 1u64 <= {max_len}u64 - {total}"),
                    format!("{total} += 1u64"),
                ]
            } else {
                vec![
                    format!("assert {separator}.len() <= {max_len}u64 - {total}"),
                    format!("{total} += {separator}.len()"),
                ]
            };
            total_steps.push(format!(
                "if {total_at} != 0 {}",
                block(&separator_steps)
            ));
        }
        total_steps.push(format!("{total_at} += 1"));
        lines.push(format!(
            "while {total_at} < {parts}.len() {}",
            block(&total_steps)
        ));
        lines.push(format!("let {out}: Vec<{element_ty}> = []"));
        lines.push(format!("let {at}: u64 = 0"));
        let mut steps = Vec::new();
        if sep.is_some() {
            let separator_copy = if scalar_separator {
                vec![format!("{out}.push({separator}.clone())")]
            } else {
                vec![
                    format!("let {sep_at}: u64 = 0"),
                    format!(
                        "while {sep_at} < {separator}.len() {}",
                        block(&[
                            format!("{out}.push({separator}[{sep_at}].clone())"),
                            format!("{sep_at} += 1"),
                        ])
                    ),
                ]
            };
            steps.push(format!(
                "if {at} != 0 {}",
                block(&separator_copy)
            ));
        }
        steps.extend([
            format!("let {part_at}: u64 = 0"),
            format!(
                "while {part_at} < {parts}[{at}].len() {}",
                block(&[
                    format!("{out}.push({parts}[{at}][{part_at}].clone())"),
                    format!("{part_at} += 1"),
                ])
            ),
            format!("{at} += 1"),
        ]);
        lines.push(format!("while {at} < {parts}.len() {}", block(&steps)));
        lines.push(out);
        Ok(block(&lines))
    }

    fn join_text(
        &mut self,
        call: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        sep: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        let item = self.join_element(receiver).ok_or("join receiver")?;
        if !self.join_text_type(item.peel_refs())
            && !crate::types::cow_str(self.tcx, item)
            && let Some(element) = self.scalar_sequence_element(item)
        {
            return self.join_sequence(call, receiver, sep, item, element);
        }
        let cow_items = crate::types::cow_str(self.tcx, item);
        let helper = if cow_items {
            "baJoinCowText"
        } else if self.join_text_type(item.peel_refs()) {
            "baJoinText"
        } else {
            return Err("join element".into());
        };
        // Use only standard text coercions. expr lowers Cow's Deref to
        // baCowStrRead, leaving the original discriminant and value intact.
        if let Some(s) = sep {
            let ty = self.check.expr_ty(s).peel_refs();
            if !self.join_text_type(ty) && !crate::types::cow_str(self.tcx, ty) {
                return Err("join separator".into());
            }
        }
        let parts = self.join_parts(receiver, item)?;
        // Text concat is join with an empty separator, including on [].
        let separator = match sep {
            // Box<str> is already a Blood str. Read the box directly before
            // the standard Deref coercion to &str, without consuming it.
            Some(s) if self.check.expr_ty(s).peel_refs().is_box() => match s.kind {
                E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, inner) => self.expr(inner)?,
                E::Path(ref path) => self.path(s, path)?,
                _ => self.expr(s)?,
            },
            Some(s) => self.expr(s)?,
            None => "\"\"".into(),
        };
        if self.unique_local(helper.into()) != helper {
            return Err("join helper name collision".into());
        }
        if cow_items {
            self.program.types.cow_str_used.set(true);
        }
        self.helper(helper);
        Ok(format!("{helper}({parts}, {separator})"))
    }

    // Slice comparisons dispatch PartialEq::eq on elements of the same type.
    // An impl for a different RHS cannot supply this operation.
    fn slice_equality_witness(&mut self, elem: Ty<'tcx>) -> Option<String> {
        let owner = self.tcx.lang_items().get(crate::LangItem::PartialEq)?;
        let concrete = !matches!(elem.kind(), ty::Param(_));
        if concrete {
            self.program.concrete_local_witness(owner, elem)?;
            self.concrete_witnesses.push((owner, elem));
        } else {
            let copy = self.tcx.lang_items().copy_trait()?;
            let bounds = self.tcx.param_env(self.id).caller_bounds();
            let mut traits = bounds.filter_map(|clause| clause.as_trait_clause())
                .map(|bound| bound.skip_binder())
                .filter(|bound| bound.self_ty() == elem);
            if !traits.clone().any(|bound| bound.def_id() == copy)
                || !traits.any(|bound| bound.def_id() == owner && bound.trait_ref.args.type_at(1) == elem)
            {
                return None;
            }
        }
        let method = self.tcx.associated_items(owner).in_definition_order()
            .find(|item| item.name().as_str() == "eq")?.def_id;
        self.operations.push(Operation {
            owner,
            method,
            name: "eq".into(),
            declaration: "fn eq(arg0: Self, arg1: Self) -> bool".into(),
            result: "bool".into(),
            arg_count: 2,
            fallible: false,
            error_value: false,
            constant: false,
            projection: None,
            method_types: Vec::new(),
            concrete_witness: concrete,
            nested_witness: None,
            byte_buffer_args: Vec::new(),
        });
        Some(crate::types::trait_name(self.tcx, owner))
    }

    fn slice_affix(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        pattern: &'tcx Expr<'tcx>,
        suffix: bool,
    ) -> Code {
        let element = |expr: &'tcx Expr<'tcx>| match self.check.expr_ty(expr).peel_refs().kind() {
            ty::Slice(item) | ty::Array(item, _) => Some(*item),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                Some(args.type_at(0))
            }
            _ => None,
        };
        let item = element(receiver).ok_or("slice comparison receiver")?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if element(pattern) != Some(item) || !self.tcx.type_is_copy_modulo_regions(env, item) {
            return Err("slice comparison element".into());
        }
        let id = e.hir_id.local_id.as_u32();
        let [values, needle, at, same] = ["Values", "Needle", "At", "Same"]
            .map(|part| self.unique_local(format!("baAffix{part}{id}")));
        let ty = self.ty(item)?;
        let mut lines = vec![
            format!("let {values}: [{ty}] = {}", self.slice_operand(receiver)?),
            format!("let {needle}: [{ty}] = {}", self.slice_operand(pattern)?),
            format!("let {same} = {values}.len() >= {needle}.len()"),
            format!("let {at}: u64 = 0"),
        ];
        // Subtract only after the length test. Compare in increasing index
        // order for both directions, stopping at the first unequal element.
        let index = if suffix {
            format!("{values}.len() - {needle}.len() + {at}")
        } else {
            at.clone()
        };
        let left = format!("{values}[{index}]");
        let right = format!("{needle}[{at}]");
        let comparison = if let Some(witness) = self.slice_equality_witness(item) {
            format!("{witness}.eq({left}, {right})")
        } else {
            self.typed_equality_test(&[receiver, pattern], item, &left, &right)?
        };
        lines.push(format!(
            "while {same} && {at} < {needle}.len() {{ {same} = {comparison}; {at} += 1 }}"
        ));
        lines.push(same);
        Ok(block(&lines))
    }

    fn slice_contains(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Code {
        let (elem, vector) = match self.check.expr_ty(receiver).peel_refs().kind() {
            ty::Slice(elem) | ty::Array(elem, _) => (*elem, false),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                (args.type_at(0), true)
            }
            _ => return Err("contains of a non-slice".into()),
        };
        if self.native_equality(elem) {
            // Only Vec has native contains. Copying these built-in values
            // preserves equality without calling user code.
            let recv = self.expr(receiver)?;
            let needle = self.expr(value)?;
            // A shared slice returned by a call may be an owned Vec snapshot.
            // Coerce either representation to a view before copying it.
            if self.check.expr_ty(receiver).peel_refs().is_slice()
                && matches!(receiver.kind, E::Call(..) | E::MethodCall(..))
            {
                let view = self.unique_local(format!("baSlice{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("let {view}: [{}] = {recv}", self.ty(elem)?),
                    format!("{view}.to_vec().contains({needle})"),
                ]));
            }
            let copy = if vector { "" } else { ".to_vec()" };
            return Ok(format!("{recv}{copy}.contains({needle})"));
        }

        // Local types do not automatically implement Blood Eq. Compare
        // derived, Copy values by their fields or variant, never by identity.
        let unsupported = "contains of a non-scalar element";
        if !self.program.types.is_copy(elem) {
            return Err(unsupported.into());
        }
        let n = e.hir_id.local_id.as_u32();
        let [haystack, needle, item, found] = ["Values", "Needle", "Item", "Found"]
            .map(|name| self.unique_local(format!("baContains{name}{n}")));
        let equal = if let Some(witness) = self.slice_equality_witness(elem) {
            format!("{witness}.eq({item}, {needle})")
        } else if !matches!(elem.kind(), ty::Adt(def, _) if def.did().is_local())
            || !elem.is_structural_eq_shallow(self.tcx)
        {
            return Err(unsupported.into());
        } else if let ty::Adt(def, _) = elem.kind()
            && def.is_enum() && def.all_fields().next().is_none()
        {
            let mut arms = Vec::new();
            for variant in def.variants().iter() {
                let name = ident(variant.name);
                arms.push(format!("(.{name}, .{name}) => true"));
            }
            arms.push("_ => false".into());
            format!("(match ({item}, {needle}) {{ {} }})", arms.join(", "))
        } else {
            let tests = self
                .structural_equality(&item, elem, &needle)
                .map_err(|_| unsupported)?;
            if tests.is_empty() {
                "true".into()
            } else {
                tests.join(" && ")
            }
        };
        // Bind both expressions once, in order, even when the slice is empty.
        let ty = self.ty(elem)?;
        Ok(block(&[
            format!("let {haystack}: [{ty}] = {}", self.expr(receiver)?),
            format!("let {needle}: {ty} = {}", self.expr(value)?),
            format!("let {found} = false"),
            format!("for {item} in {haystack} {{ if {equal} {{ {found} = true; break }} }}"),
            found,
        ]))
    }

    pub(super) fn unchecked_slice_method(
        &self,
        expr: &'tcx Expr<'tcx>,
        mutable: bool,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, table, [index], _) = expr.kind else {
            return None;
        };
        let id = self.check.type_dependent_def_id(expr.hir_id)?;
        let name = if mutable {
            "get_unchecked_mut"
        } else {
            "get_unchecked"
        };
        if !self.inherent_slice_method(id, &[name]) || !self.builtin_index(table, index) {
            return None;
        }
        let adjusted = self.check.expr_ty_adjusted(table);
        let mutable_receiver = matches!(adjusted.kind(), ty::Ref(_, _, hir::Mutability::Mut));
        if mutable != mutable_receiver {
            return None;
        }
        Some((table, index))
    }

    // MaybeUninit<u8> is represented as Option<u8>. Only a discarded
    // write result can be lowered without carrying the returned &mut u8.
    pub(super) fn discarded_byte_write(
        &mut self,
        mut call: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        // The semicolon can follow an unsafe block around the call.
        while let E::Block(body, None) = call.kind
            && body.stmts.is_empty()
            && let Some(tail) = body.expr
        {
            call = tail;
        }
        let E::MethodCall(_, slot, [value], _) = call.kind else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let Some(id) = self.check.type_dependent_def_id(call.hir_id) else {
            return Ok(None);
        };
        if tcx.item_name(id).as_str() != "write"
            || tcx.trait_of_assoc(id).is_some()
            || self.check.expr_ty(value) != tcx.types.u8
            || !tcx.impl_of_assoc(id).is_some_and(|owner| {
                tcx.type_of(owner)
                    .skip_binder()
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::MaybeUninit))
            })
        {
            return Ok(None);
        };
        let (buffer, index) = match slot.kind {
            E::Index(base, index, _) if self.builtin_index(base, index) => (base, index),
            _ => match self.unchecked_slice_method(slot, true) {
                Some(place) => place,
                None => return Ok(None),
            },
        };
        let element = match *self.check.expr_ty(buffer).peel_refs().kind() {
            ty::Slice(item) | ty::Array(item, _) if self.update_place(buffer) => item,
            _ => return Ok(None),
        };
        if !matches!(element.kind(), ty::Adt(def, args)
            if tcx.is_lang_item(def.did(), LangItem::MaybeUninit) && args.type_at(0) == tcx.types.u8)
        {
            return Ok(None);
        }
        // Rust borrows the slot before evaluating the byte expression.
        let dest = self.expr(buffer)?;
        let at = self.unique_local(format!("baByteIndex{}", call.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {at}: u64 = {}", self.expr(index)?),
            format!("assert {at} < {dest}.len()"),
            format!("{dest}[{at}] = Option<u8>.Some({})", self.expr(value)?),
        ])))
    }

    pub(super) fn checked_slice_read(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::Unary(UnOp::Deref, unwrap) = e.kind else {
            return None;
        };
        if let Some((table, index)) = self
            .unchecked_slice_method(unwrap, false)
            .or_else(|| self.unchecked_slice_method(unwrap, true))
        {
            let element = self.check.expr_ty(e);
            return (self.plain_copy_data(element) && !self.program.types.borrowed(element))
                .then_some((table, index));
        }
        let E::MethodCall(_, option, [], _) = unwrap.kind else {
            return None;
        };
        let unwrap_id = self.check.type_dependent_def_id(unwrap.hir_id)?;
        if !self.is_option_unwrap(unwrap_id) {
            return None;
        }
        let E::MethodCall(_, table, [index], _) = option.kind else {
            return None;
        };
        let get_id = self.check.type_dependent_def_id(option.hir_id)?;
        if get_id.is_local()
            || !matches!(
                self.tcx.def_path_str(get_id).as_str(),
                "core::slice::<impl [T]>::get"
                    | "core::slice::<impl [T]>::get_mut"
                    | "std::slice::<impl [T]>::get"
                    | "std::slice::<impl [T]>::get_mut"
            )
        {
            return None;
        }
        let container = self.check.expr_ty(table).peel_refs();
        let element = self.check.expr_ty(e);
        ((container.is_array() || container.is_slice())
            && element.is_numeric()
            && self.check.expr_ty(index).is_usize())
        .then_some((table, index))
    }

    // Into's blanket impl alone is not proof: it can delegate to a user
    // From impl. Resolve both steps with the instantiated HIR types, and
    // require either the blanket signatures or alloc's concrete text
    // conversion. A user impl cannot cover an unconstrained source
    // parameter for these foreign types.
    fn opaque_error_conversion(
        &self,
        call: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, String)> {
        let tcx = self.tcx;
        let dest = self.check.expr_ty(call);
        // Instantiating a generic Into bound can retain an unsize adjustment
        // that only shortens the lifetime of the same trait object.
        if !self.program.types.opaque_error_box(dest)
            || tcx.erase_and_anonymize_regions(dest)
                != tcx.erase_and_anonymize_regions(self.check.expr_ty_adjusted(call))
            || !self.check.expr_adjustments(call).iter().all(|adj| {
                matches!(adj.kind, Adjust::Pointer(ty::adjustment::PointerCoercion::Unsize))
            })
        {
            return None;
        }
        let (method, args, input) = match call.kind {
            E::MethodCall(_, receiver, [], _) => (
                self.check.type_dependent_def_id(call.hir_id)?,
                self.check.node_args(call.hir_id),
                receiver,
            ),
            E::Call(fun, [arg]) if matches!(fun.kind, E::Path(_)) => {
                let ty::FnDef(id, args) = *self.check.expr_ty(fun).kind() else {
                    return None;
                };
                (id, args.skip_binder(), arg)
            }
            _ => return None,
        };
        let source = self.check.expr_ty(input);
        let name = self.program.types.opaque_error_payload(source)?;
        if !self.check.expr_adjustments(input).is_empty() {
            return None;
        }
        let owner = tcx.trait_of_assoc(method)?;
        let from = tcx.get_diagnostic_item(sym::From)?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if tcx.is_diagnostic_item(sym::Into, owner) {
            let into = ty::Instance::try_resolve(tcx, env, method, args).ok()??;
            let imp = tcx.trait_impl_of_assoc(into.def_id())?;
            let blanket = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
            if !matches!(blanket.self_ty().kind(), ty::Param(_))
                || !matches!(blanket.args.type_at(1).kind(), ty::Param(_))
            {
                return None;
            }
        } else if owner != from {
            return None;
        }
        let convert = tcx
            .associated_items(from)
            .in_definition_order()
            .find(|item| item.is_fn())?;
        let args = tcx.mk_args(&[dest.into(), source.into()]);
        let boxed = ty::Instance::try_resolve(tcx, env, convert.def_id, args).ok()??;
        let imp = tcx.trait_impl_of_assoc(boxed.def_id())?;
        let boxing = tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
        let payload = boxing.args.type_at(1);
        let standard_payload = if self.program.types.boxed_error_text(source) {
            tcx.crate_name(imp.krate).as_str() == "alloc"
                && tcx.erase_and_anonymize_regions(payload) == tcx.erase_and_anonymize_regions(source)
        } else {
            matches!(payload.kind(), ty::Param(_))
        };
        if !standard_payload
            || tcx.erase_and_anonymize_regions(boxing.self_ty())
                != tcx.erase_and_anonymize_regions(dest)
        {
            return None;
        }
        Some((input, name))
    }

    pub(super) fn primitive_conversion(&self, id: DefId, arg: &Expr<'tcx>, dest: Ty<'tcx>) -> bool {
        let scalar = |ty: Ty<'tcx>| ty.is_numeric() || ty.is_bool() || ty.is_char();
        if !scalar(self.check.expr_ty(arg)) || !scalar(dest) {
            return false;
        }
        self.tcx.trait_of_assoc(id).is_some_and(|tr| {
            self.tcx.is_diagnostic_item(sym::From, tr) || self.tcx.is_diagnostic_item(sym::Into, tr)
        })
    }

    // Vec and VecDeque have the same owned sequence representation in
    // Blood. The standard conversions preserve logical order in both
    // directions, so they are the identity in this model.
    fn vec_vec_deque_conversion(&self, id: DefId, arg: &Expr<'tcx>, dest: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        if !tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_diagnostic_item(sym::From, tr) || tcx.is_diagnostic_item(sym::Into, tr)
        }) {
            return false;
        }
        let (ty::Adt(source_def, source_args), ty::Adt(dest_def, dest_args)) =
            (self.check.expr_ty(arg).kind(), dest.kind())
        else {
            return false;
        };
        let vec = |def: &ty::AdtDef| tcx.is_diagnostic_item(sym::Vec, def.did());
        let deque = |def: &ty::AdtDef| {
            tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
        };
        ((vec(source_def) && deque(dest_def)) || (deque(source_def) && vec(dest_def)))
            && source_args == dest_args
            && self.program.types.global_allocator(source_args)
    }

    // On Unix the standard conversion from str, String or OsStr to
    // PathBuf stores exactly the same bytes. Custom AsRef<OsStr> impls can
    // run arbitrary code and are rejected by the type check.
    fn path_text_conversion(&self, id: DefId, arg: &Expr<'tcx>, dest: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let conversion = tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_diagnostic_item(sym::From, tr) || tcx.is_diagnostic_item(sym::Into, tr)
        });
        let source = self.check.expr_ty(arg).peel_refs();
        conversion
            && tcx.sess.target.options.families.iter().any(|family| family == "unix")
            && dest
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| crate::types::is_std_path_buf(tcx, def.did()))
            && (source.is_str()
                || source
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String)
                        || crate::types::is_unix_os_str(tcx, def.did())))
    }

    // Vec::from copies a shared slice or moves a fixed array into the same
    // ordered vector representation. Shared generic elements use the caller's
    // Clone witness once per element in order; moving an array requires no
    // Clone implementation, so only plain owned data is admitted there.
    fn vec_sequence_conversion(
        &mut self,
        id: DefId,
        arg: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_diagnostic_item(sym::From, tr) || tcx.is_diagnostic_item(sym::Into, tr)
        }) {
            return Ok(None);
        }
        let ty::Adt(dest_def, dest_args) = dest.kind() else {
            return Ok(None);
        };
        if !tcx.is_diagnostic_item(sym::Vec, dest_def.did())
            || !self.program.types.global_allocator(dest_args)
        {
            return Ok(None);
        }
        let output_element = dest_args.type_at(0);
        let source = self.check.expr_ty(arg);
        let (element, shared) = match source.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) if let ty::Slice(element) = inner.kind() => {
                (*element, true)
            }
            ty::Array(element, _) => (*element, false),
            _ => return Ok(None),
        };
        if element != output_element {
            return Ok(None);
        }
        if shared
            && matches!(element.kind(), ty::Param(_))
            && let Some(owner) = tcx.lang_items().clone_trait()
            && self.trait_bound_proven(owner, element)
        {
            let code = self.clone_sequence_elements(arg, element)?;
            self.propagated_refs
                .borrow_mut()
                .push(ty::TraitRef::new(tcx, owner, [element]));
            return Ok(Some(code));
        }
        if element.has_non_region_param() || self.program.types.borrowed(element) {
            return Ok(None);
        }
        if !element.is_numeric()
            && !element.is_bool()
            && !element.is_char()
            && !self.plain_copy_data(element)
        {
            return Ok(None);
        }
        if shared && self.handwritten_clone(element) {
            return Ok(None);
        }
        let input = if shared {
            self.join_parts(arg, element)?
        } else {
            self.expr(arg)?
        };
        // Give empty literals and zero-length repeats their array type.
        let sequence = self.unique_local("baSequence".into());
        let ty = self.ty(source)?;
        Ok(Some(block(&[
            format!("let {sequence}: {ty} = {input}"),
            format!("{sequence}.to_vec()"),
        ])))
    }

    // Every text type is an owned copy in Blood, so these only differ in Rust.
    fn text_conversion(&self, id: DefId, arg: &Expr<'tcx>, dest: Ty<'tcx>) -> bool {
        let tcx = self.tcx;
        let source = self.check.expr_ty(arg);
        let string = |ty: Ty<'tcx>| {
            ty.ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String))
        };
        let types = &self.program.types;
        let conversion = tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_diagnostic_item(sym::From, tr) || tcx.is_diagnostic_item(sym::Into, tr)
        }) && (source.peel_refs().is_str() || string(source));
        let clone = tcx
            .trait_of_assoc(id)
            .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Clone))
            && types.shared_text(source.peel_refs());
        types.shared_text(dest) && (conversion || clone)
    }

    // The standard From<&[T]> for Arc<[T]> and Rc<[T]> clones each
    // element. Only snapshot types with an inert clone and destructor.
    fn shared_slice_conversion(
        &mut self,
        id: DefId,
        arg: &'tcx Expr<'tcx>,
        dest: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some(item) = self.program.types.shared_handle_slice_element(dest) else {
            return Ok(None);
        };
        let source = self.check.expr_ty(arg);
        if !crate::types::shared_slice(source)
            || self.program.types.shared_handle_target(dest) != Some(source.peel_refs())
            || !tcx.trait_of_assoc(id).is_some_and(|tr| {
                tcx.is_diagnostic_item(sym::From, tr) || tcx.is_diagnostic_item(sym::Into, tr)
            })
            || !(item.is_primitive()
                || item.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String)))
        {
            return Ok(None);
        }
        let input = self.join_parts(arg, item)?;
        let ty = self.ty(item)?;
        let view = self.unique_local("baSharedSlice".into());
        Ok(Some(block(&[
            format!("let {view}: [{ty}] = {input}"),
            format!("{view}.to_vec()"),
        ])))
    }

    pub(super) fn resolve(&self, id: DefId, site: hir::HirId) -> DefId {
        self.resolved(id, self.check.node_args(site)).0
    }

    // Type-match the self type of a trait impl, collecting the impl's type
    // parameters. This is a conservative one-way match: every impl parameter
    // must be determined by the actual type and all other structure must be
    // identical.
    fn match_impl_type(
        pattern: Ty<'tcx>,
        actual: Ty<'tcx>,
        map: &mut HashMap<u32, Ty<'tcx>>,
    ) -> bool {
        match (pattern.kind(), actual.kind()) {
            (ty::Param(param), _) => match map.entry(param.index) {
                std::collections::hash_map::Entry::Vacant(entry) => {
                    entry.insert(actual);
                    true
                }
                std::collections::hash_map::Entry::Occupied(entry) => *entry.get() == actual,
            },
            (ty::Adt(def, pargs), ty::Adt(actual_def, aargs)) => {
                def == actual_def
                    && pargs.len() == aargs.len()
                    && pargs.iter().zip(aargs.iter()).all(|(p, a)| match (p.as_type(), a.as_type()) {
                        (Some(p), Some(a)) => Self::match_impl_type(p, a, map),
                        (None, None) => p == a,
                        _ => false,
                    })
            }
            (ty::Ref(_, pin, pm), ty::Ref(_, ain, am)) => {
                pm == am && Self::match_impl_type(*pin, *ain, map)
            }
            (ty::Array(pin, pc), ty::Array(ain, ac)) => {
                pc == ac && Self::match_impl_type(*pin, *ain, map)
            }
            (ty::Slice(pin), ty::Slice(ain)) => Self::match_impl_type(*pin, *ain, map),
            (ty::Tuple(pin), ty::Tuple(ain)) => {
                pin.len() == ain.len()
                    && pin.iter().zip(ain.iter()).all(|(p, a)| Self::match_impl_type(p, a, map))
            }
            _ => pattern == actual,
        }
    }

    // Given Wrapper<T>: Read<Item = T>, rustc can select the caller
    // predicate instead of the dependency impl. The predicate proves the
    // trait but does not separately expose every bound on that impl. For
    // a shared projected slice require a unique possible impl even before
    // testing its bounds, and check the equality against the impl itself.
    fn unique_slice_provider(
        &self,
        tr: DefId,
        method: DefId,
        actual: Ty<'tcx>,
        imp: DefId,
        impl_args: ty::GenericArgsRef<'tcx>,
    ) -> bool {
        let tcx = self.tcx;
        if !matches!(tcx.def_kind(method), DefKind::AssocFn)
            || tcx.generics_of(method).count() != 1
            || impl_args.is_empty()
            // Fundamental wrappers permit new impls in downstream crates.
            || actual.ty_adt_def().is_none_or(|def| def.is_fundamental())
        {
            return false;
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [input] = sig.inputs() else { return false };
        let ty::Ref(_, receiver, hir::Mutability::Not) = *input.kind() else {
            return false;
        };
        let ty::Ref(_, output, hir::Mutability::Not) = *sig.output().kind() else {
            return false;
        };
        let ty::Slice(element) = *output.kind() else {
            return false;
        };
        let ty::Alias(_, projection) = element.kind() else {
            return false;
        };
        let ty::AliasTyKind::Projection { def_id: item } = projection.kind else {
            return false;
        };
        if tcx.parent(item) != tr
            || projection.args.len() != 1
            || !matches!(receiver.kind(), ty::Param(param) if param.index == 0)
            || projection.args.type_at(0) != receiver
        {
            return false;
        }
        let Some(&value) = tcx.impl_item_implementor_ids(imp).get(&item) else {
            return false;
        };
        if tcx.generics_of(value).count() != impl_args.len() {
            return false;
        }
        let element = tcx
            .type_of(value)
            .instantiate(tcx, impl_args)
            .skip_normalization();
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !tcx.type_is_copy_modulo_regions(env, element)
            || !env.param_env.caller_bounds().any(|clause| {
                let Some(predicate) = clause.as_projection_clause() else {
                    return false;
                };
                let predicate = predicate.skip_binder();
                predicate.def_id() == item
                    && predicate.projection_term.self_ty() == actual
                    && predicate.term.as_type() == Some(element)
            })
        {
            return false;
        }
        // Blanket, specialized and more specific impls could change the
        // dispatch at monomorphization time. Only unrelated nominal types
        // are trivially disjoint.
        tcx.all_impls(tr).all(|other| {
            other == imp
                || tcx
                    .type_of(other)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()
                    .is_some_and(|def| Some(def) != actual.ty_adt_def())
        })
    }

    // A dependency trait implemented for a dependency type is closed by the
    // orphan rule: downstream crates cannot add another impl for that pair.
    // Typechecking sometimes selects a redundant caller where-clause instead
    // of the unique real impl (notably when the clause also fixes an
    // associated type). In that closed case, resolve the coherent impl after
    // proving the trait obligation in the caller environment.
    fn external_coherent_impl_method(
        &self,
        tr: DefId,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        if tr.is_local() || args.is_empty() {
            return None;
        }
        let actual = args.type_at(0);
        let implementor = actual.ty_adt_def()?;
        if implementor.did().is_local() {
            return None;
        }
        let infcx = self.tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            self.tcx,
            ObligationCause::dummy(),
            self.tcx.param_env(self.id),
            ty::TraitRef::from_assoc(self.tcx, tr, args),
        );
        if !infcx.predicate_must_hold_modulo_regions(&obligation) {
            return None;
        }
        let actual_trait = ty::TraitRef::from_assoc(self.tcx, tr, args);
        let param_env = self.tcx.param_env(self.id);
        let mut found = Vec::new();
        for imp in self.tcx.all_impls(tr) {
            if self.tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
                || !self.tcx.defaultness(imp).is_final()
            {
                continue;
            }
            let imp_trait = self.tcx.impl_trait_ref(imp).instantiate_identity().skip_normalization();
            let imp_generics = self.tcx.generics_of(imp);
            if imp_generics
                .own_params
                .iter()
                .any(|param| !matches!(param.kind, ty::GenericParamDefKind::Type { .. }))
            {
                continue;
            }
            let mut map = HashMap::new();
            if !Self::match_impl_type(imp_trait.self_ty(), actual, &mut map) {
                continue;
            }
            let imp_count = self.tcx.generics_of(imp).count();
            let mut instantiation = Vec::new();
            let mut complete = true;
            for index in 0..imp_count as u32 {
                let Some(ty) = map.get(&index) else {
                    complete = false;
                    break;
                };
                instantiation.push((*ty).into());
            }
            if !complete {
                continue;
            }
            let impl_args = self.tcx.mk_args(&instantiation);
            let instantiated_trait = self.tcx.impl_trait_ref(imp).instantiate(self.tcx, impl_args);
            if instantiated_trait.skip_normalization() != actual_trait {
                continue;
            }
            let clauses = self.tcx.clauses_of(imp).instantiate(self.tcx, impl_args);
            let missing_bound = clauses.into_iter().any(|(clause, _)| {
                let obligation = Obligation::new(
                    self.tcx,
                    ObligationCause::dummy(),
                    param_env,
                    clause.skip_normalization(),
                );
                !infcx.predicate_must_hold_modulo_regions(&obligation)
            });
            if missing_bound
                && !self.unique_shared_impl(actual_trait, id, imp, impl_args)
                && !self.unique_slice_provider(tr, id, actual, imp, impl_args)
            {
                continue;
            }
            found.push((imp, impl_args));
        }
        if found.len() != 1 {
            return None;
        }
        let (imp, impl_args) = found.pop()?;
        let target = *self.tcx.impl_item_implementor_ids(imp).get(&id)?;
        if self.tcx.generics_of(target).count() != self.tcx.generics_of(imp).count() {
            return None;
        }
        Some((target, impl_args))
    }

    // A caller can require Wrapper<T>: Read without naming all the
    // bounds on the dependency's impl. For a trait with only Self, no
    // downstream crate can add another impl for a foreign, non-fundamental
    // wrapper. If every other impl has a different nominal receiver, the
    // proven obligation above therefore selects this impl for every valid
    // substitution. Keep the Copy proof independent of those hidden bounds.
    fn unique_shared_impl(
        &self,
        trait_ref: ty::TraitRef<'tcx>,
        method: DefId,
        candidate: DefId,
        impl_args: ty::GenericArgsRef<'tcx>,
    ) -> bool {
        let tcx = self.tcx;
        let Some(wrapper) = trait_ref.self_ty().ty_adt_def() else {
            return false;
        };
        if trait_ref.args.len() != 1
            || wrapper.is_fundamental()
            || tcx.def_kind(method) != DefKind::AssocFn
        {
            return false;
        }
        let sig = tcx
            .fn_sig(method)
            .instantiate_identity()
            .skip_normalization()
            .skip_binder();
        let [input] = sig.inputs() else { return false };
        if !matches!(input.kind(), ty::Ref(_, ty, hir::Mutability::Not) if ty.is_param(0))
            || !matches!(sig.output().kind(), ty::Ref(_, _, hir::Mutability::Not))
        {
            return false;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        impl_args
            .types()
            .all(|t| tcx.type_is_copy_modulo_regions(env, t))
            && tcx.all_impls(trait_ref.def_id).all(|other| {
                other == candidate
                    || matches!(
                        tcx.type_of(other).instantiate_identity().skip_normalization().kind(),
                        ty::Adt(def, _) if *def != wrapper
                    )
            })
    }

    pub(super) fn resolved(
        &self,
        id: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> (DefId, ty::GenericArgsRef<'tcx>) {
        if let Some(tr) = self.tcx.trait_of_assoc(id) {
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if let Ok(Some(instance)) = ty::Instance::try_resolve(self.tcx, env, id, args) {
                return (instance.def_id(), instance.args);
            }
            if let Some(resolved) = self.external_coherent_impl_method(tr, id, args) {
                return resolved;
            }
        }
        (id, args)
    }

    // Restrict substitutions to a finite set. In particular a recursive
    // call growing T into Vec<T> must not spawn an unbounded worklist.
    pub(super) fn call_key(
        &self,
        target: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Result<Key<'tcx>, String> {
        if target.is_local()
            && let Some(view) = crate::types::shared_as_ref_view(self.tcx, target, args)
        {
            self.check_ordering(Key::original(target), view)?;
            let key = Key {
                id: target,
                args: Some(view),
                array_views: 0,
            };
            self.propagation_key_edges.borrow_mut().push((key, view));
            return Ok(key);
        }
        let key = self.specialization_key(target, args)?;
        // A partial instance has its own Copy and trait requirements.
        // The unspecialized body's fallback bounds can be stricter.
        let checked = if key.is_partial() {
            key
        } else {
            Key::original(target)
        };
        self.check_ordering(checked, args)?;
        if key.args.is_none()
            && self
                .program
                .functions
                .get(&key)
                .is_some_and(|f| f.fmt_lower_hex)
        {
            // The generic entry point takes an explicit formatting witness.
            // For a concrete tuple, specialize the forwarding body so rustc
            // resolves the actual impl, just as for scalar instantiations.
            if args.len() == 1
                && let Some(t) = args[0].as_type()
                && let ty::Tuple(fields) = t.kind()
                && fields
                    .iter()
                    .all(|t| t.is_primitive() && !wide_int(t) && !t.is_str())
            {
                let key = Key {
                    id: target,
                    args: Some(args),
                    array_views: 0,
                };
                self.propagation_key_edges.borrow_mut().push((key, args));
                return Ok(key);
            }
            return Err("unresolved LowerHex formatter witness".into());
        }
        self.propagation_key_edges.borrow_mut().push((key, args));
        Ok(key)
    }

    // A local struct of scalars and shared slices with only lifetime
    // parameters gives a finite set of concrete implementations. Resolve
    // just the operations this fallible helper uses. Its generic Blood
    // trait may also contain unrelated methods without a usable witness.
    fn slice_witness(
        &self,
        target: DefId,
        index: usize,
        actual: Ty<'tcx>,
    ) -> bool {
        let ty::Adt(def, params) = *actual.kind() else {
            return false;
        };
        if !def.did().is_local()
            || !def.is_struct()
            || def.has_dtor(self.tcx)
            || params.is_empty()
            || params.iter().any(|p| p.as_region().is_none())
            || self.program.types.is_partial_view(actual)
        {
            return false;
        }
        let mut has_slice = false;
        for field in def.all_fields() {
            let ty = field.ty(self.tcx, params).skip_normalization();
            if crate::types::shared_slice(ty) {
                has_slice = true;
            } else if !ty.is_primitive() {
                return false;
            }
        }
        let key = Key::original(target);
        if !has_slice || !self.program.functions.get(&key).is_some_and(|f| {
            f.traits.iter().any(|(owner, p)| owner.is_local() && *p as usize == index)
        }) {
            return false;
        }
        let Ok(sig) = normalized_signature(self.tcx, key) else {
            return false;
        };
        result_parts(self.tcx, sig.output()).is_some()
            && sig.inputs().iter().any(|ty| matches!(ty.kind(),
                ty::Ref(_, inner, _) if matches!(inner.kind(), ty::Param(p) if p.index as usize == index)))
            && !sig.inputs().iter().any(|ty| matches!(ty.kind(), ty::Param(p) if p.index as usize == index))
    }

    // Specialize one vector-backed implementor of a local trait over a
    // projection. The other parameters must be inferable directly from
    // the mutable receiver. Keep their indices in the callee's environment
    // so normalization and method selection can use its caller bounds.
    fn partial_receiver_key(
        &self,
        target: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Option<Key<'tcx>> {
        let tcx = self.tcx;
        let identity = ty::GenericArgs::identity_for_item(tcx, target);
        if args.len() != identity.len() || args.len() < 2 {
            return None;
        }
        let inputs = tcx.fn_sig(target).skip_binder().inputs().skip_binder();
        let ty::Ref(_, receiver, hir::Mutability::Mut) = inputs.first()?.kind() else {
            return None;
        };
        let ty::Adt(_, fields) = receiver.kind() else {
            return None;
        };
        // A snapshot of the concrete receiver can satisfy the operations
        // that required Copy in the generic body. Other type parameters
        // (e.g. a visitor) stay in the callee's own parameter space.
        if let Some(function) = self.program.functions.get(&Key::original(target)) {
            let mut mixed = identity.to_vec();
            let valid = args.iter().enumerate().all(|(index, actual)| {
                if actual == identity[index] || actual.as_region().is_some() {
                    return true;
                }
                let Some(ty) = actual.as_type() else {
                    return false;
                };
                if matches!(ty.kind(), ty::Param(_)) {
                    return true;
                }
                if !fields.contains(&identity[index])
                    || ty.has_non_region_param()
                    || !(function.copies.contains(&(index as u32)) || function.copy_relaxed)
                    || self.program.types.is_copy(ty)
                    || !self.program.types.snapshot_cloneable_data(ty)
                {
                    return false;
                }
                mixed[index] = actual;
                true
            });
            if valid && mixed.as_slice() != identity.as_slice() {
                return Some(Key {
                    id: target,
                    args: Some(tcx.erase_and_anonymize_regions(tcx.mk_args(&mixed))),
                    array_views: 0,
                });
            }
        }
        let mut concrete = None;
        for (index, actual) in args.iter().enumerate() {
            if !fields.iter().any(|arg| arg == identity[index]) {
                return None;
            }
            match actual.as_type()?.kind() {
                ty::Param(p) if p.index as usize == index => (),
                ty::Adt(def, params) if tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    let element = params.type_at(0);
                    if concrete.is_some() || params.has_non_region_param()
                        || !element.is_primitive() || wide_int(element) || element.is_str()
                    {
                        return None;
                    }
                    concrete = Some(index);
                }
                _ => return None,
            }
        }
        let index = concrete?;
        let projected = tcx.param_env(target).caller_bounds().any(|clause| {
            let Some(bound) = clause.as_trait_clause() else {
                return false;
            };
            let bound = bound.skip_binder();
            bound.def_id().is_local()
                && bound.self_ty() == identity.type_at(index)
                && bound.trait_ref.args.types().skip(1).any(|t| {
                    matches!(t.kind(), ty::Alias(_, alias)
                        if matches!(alias.kind, ty::AliasTyKind::Projection { .. })
                            && matches!(alias.args.type_at(0).kind(), ty::Param(p)
                                if p.index as usize != index))
                })
        });
        projected.then(|| Key {
            id: target,
            args: Some(tcx.mk_args_from_iter(identity.iter().enumerate().map(|(i, param)| {
                if i == index { args[i] } else { param }
            }))),
            array_views: 0,
        })
    }

    pub(super) fn specialization_key(
        &self,
        target: DefId,
        args: ty::GenericArgsRef<'tcx>,
    ) -> Result<Key<'tcx>, String> {
        if !target.is_local() || args.iter().all(|a| a.as_region().is_some()) {
            return Ok(Key::original(target));
        }
        if self.program.functions.get(&Key::original(target))
            .is_some_and(|f| f.entry_fold.is_some() || f.group_fold.is_some() || f.boxed_receiver.is_some())
        {
            // The abstract view omits the Box owner or the consumed prefix
            // of a Vec cursor. Re-prove dispatch and layout at the call site.
            if args.has_non_region_param() || args.has_escaping_bound_vars() {
                return Err("unproven view substitution".into());
            }
            return Ok(Key {
                id: target,
                args: Some(self.tcx.erase_and_anonymize_regions(args)),
                array_views: 0,
            });
        }
        // Rust never specializes a generic body. When that body hands back a
        // mutable view, keep the generic Blood function instead of producing
        // a concrete copy: Blood correctly propagates mutable access through
        // the type parameter, while a concrete array projection would look
        // like immutable copied storage.
        let mut snapshot = None;
        let mut projected_output = None;
        if let Ok(sig) = normalized_signature(self.tcx, Key::original(target)) {
            let output = sig.output();
            if output.has_aliases() {
                projected_output = Some(output);
            }
            // A shared &T can use an owned structural snapshot once T is
            // concrete, even if the generic declaration required Copy.
            if let ty::Ref(_, inner, hir::Mutability::Not) = output.kind()
                && let ty::Param(param) = inner.kind()
            {
                snapshot = args.get(param.index as usize).and_then(|arg| arg.as_type());
            }
            // A proven Vec field projection remains a slice of its lender
            // even after specialization. Arrays still take the generic path.
            if (crate::types::mutable_view(self.tcx, output) || crate::types::mutable_unit(output))
                && self.program.functions.get(&Key::original(target))
                    .and_then(|f| f.field_slice.as_ref())
                    .and_then(|view| view.element(&self.program.types, args))
                    .is_none()
            {
                return Ok(Key::original(target));
            }
        }
        // Falling back to the unspecialized definition for grow::<(T, T)>
        // would pass the same unbounded recursion on to Blood.
        if target == self.id
            && args
                .types()
                .any(|t| t.has_non_region_param() && !matches!(t.kind(), ty::Param(_)))
        {
            return Err("growing recursive type arguments".into());
        }
        let scalar = |t: Ty<'tcx>| t.is_primitive() && !wide_int(t) && !t.is_str();
        // A shared str and its by-value array have exact Blood snapshots.
        // Specialize them together when the array supplies IntoIterator:
        // rustc then resolves Item and AsRef before their references erase.
        let text_array_input = self.program.functions.get(&Key::original(target)).is_some_and(|f| {
            f.traits.iter().any(|&(owner, index)| {
                let Some(actual) = args.get(index as usize).and_then(|arg| arg.as_type()) else {
                    return false;
                };
                self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
                    && matches!(*actual.kind(), ty::Array(element, len)
                        if crate::types::shared_str(element) && !len.has_non_region_param())
            })
        });
        if args.has_non_region_param()
            && let Some(key) = self.partial_receiver_key(target, args)
        {
            return Ok(key);
        }
        let supported = |t: Ty<'tcx>| match t.kind() {
            ty::Array(element, len) if text_array_input && !len.has_non_region_param() => {
                crate::types::shared_str(*element)
            }
            _ if text_array_input && crate::types::shared_str(t) => true,
            ty::Adt(def, params) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                scalar(params.type_at(0))
            }
            // A dependency implementation of a projected bound may
            // itself be generic. Resolve that instance in rustc when its
            // arguments are all scalars rather than asking Blood for an
            // unavailable external blanket implementation.
            ty::Adt(def, params) if !def.did().is_local() && def.is_struct() => {
                let projects_from_actual = |part: Ty<'tcx>| {
                    let ty::Alias(_, alias) = part.kind() else { return false };
                    let ty::AliasTyKind::Projection { def_id } = alias.kind else { return false };
                    !def_id.is_local() && alias.args.len() == 1
                        && matches!(alias.args.type_at(0).kind(), ty::Param(param)
                            if args.get(param.index as usize).and_then(|a| a.as_type()) == Some(t))
                };
                // An associated input converted into a scalar needs the
                // concrete provider just like a projected return.
                let projected_conversion = || {
                    self.tcx.param_env(target).caller_bounds().any(|clause| {
                        let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else {
                            return false;
                        };
                        bound.polarity == ty::ClausePolarity::Positive
                            && self.tcx.is_diagnostic_item(sym::Into, bound.def_id())
                            && projects_from_actual(bound.self_ty())
                            && matches!(bound.trait_ref.args.type_at(1).kind(), ty::Param(dest)
                                if args.get(dest.index as usize).and_then(|a| a.as_type()).is_some_and(scalar))
                    })
                };
                !params.is_empty()
                    && params.iter().all(|p| p.as_type().is_some_and(scalar))
                    && self.program.types.is_copy(t)
                    && (projected_output.is_some_and(|output| {
                        output.walk().filter_map(|part| part.as_type()).any(projects_from_actual)
                    }) || projected_conversion() || self.indexed_slice_owner(target, args, t)
                        || super::transparent::transparent_array(self.tcx, t)
                            .is_some_and(|layout| scalar(layout.element)))
            }
            ty::Adt(def, params) if def.did().is_local() && !params.is_empty() => {
                (params.iter().all(|p| p.as_type().is_some_and(scalar))
                    && self.program.types.is_copy(t))
                    || (params.iter().all(|p| p.as_region().is_some())
                        && args.consts().next().is_none()
                        && self.program.types.snapshot_cloneable_data(t))
            }
            ty::Adt(def, params) if def.did().is_local() && params.is_empty() => {
                self.program.types.is_copy(t)
                    || (snapshot == Some(t) && self.program.types.snapshot_cloneable_data(t))
                    || (def.is_struct()
                        && def.non_enum_variant().fields.is_empty()
                        && !def.has_dtor(self.tcx))
            }
            _ if snapshot == Some(t) && t.is_str() => true,
            _ => scalar(t),
        };
        // i128 and u128 both map to (u64, u64). A generic default method
        // cannot select a trait witness on that tuple. Keep the Rust Self
        // type in the instance key so rustc resolves the individual calls.
        let trait_method = self.tcx.trait_of_assoc(target).is_some();
        // Erasing &mut I to I here would move a copy of the iterator into
        // an IntoIterator method. Keep the reference in the instance so
        // into_iter and subsequent next calls use the original cursor.
        let borrowed_iterator = |index: usize, arg: ty::GenericArg<'tcx>| {
            let Some(ty::Ref(_, inner, hir::Mutability::Mut)) = arg.as_type().map(|t| t.kind()) else {
                return false;
            };
            inner.ty_adt_def().is_some_and(|def| def.did().is_local())
                && supported(*inner)
                && self.tcx.lang_items().iterator_trait().is_some_and(|tr| {
                    self.trait_bound_proven(tr, *inner)
                })
                && self.tcx.param_env(target).caller_bounds().any(|clause| {
                    let Some(bound) = clause.as_trait_clause() else { return false };
                    let bound = bound.skip_binder();
                    self.tcx.is_diagnostic_item(sym::IntoIterator, bound.def_id())
                        && matches!(bound.self_ty().kind(), ty::Param(p) if p.index as usize == index)
                })
        };
        // A function pointer stored in a generic owner has a concrete Blood
        // representation. Specialize the body so calls use that pointer
        // directly; an erased closure would lose its identity and captures.
        let stored_pointer = |index: usize, arg: ty::GenericArg<'tcx>| {
            matches!(arg.as_type().map(|ty| ty.kind()), Some(ty::FnPtr(..)))
                && !arg.has_non_region_param()
                && self
                    .program
                    .functions
                    .get(&Key::original(target))
                    .is_some_and(|f| !f.callables.contains_key(&(index as u32)))
                && self.tcx.param_env(target).caller_bounds().any(|clause| {
                    let Some(bound) = clause.as_trait_clause() else {
                        return false;
                    };
                    let bound = bound.skip_binder();
                    bound.self_ty().is_param(index as u32)
                        && self.tcx.fn_trait_kind_from_def_id(bound.def_id()).is_some()
                })
        };
        // A visitor implementation specialized on an exclusive loan must
        // retain the reference in its instance key. Erasing it to the
        // referent would select a by-value trait implementation instead.
        let loan_argument = |index: usize, arg: ty::GenericArg<'tcx>| {
            let Some(actual) = arg.as_type() else {
                return false;
            };
            let ty::Ref(_, inner, hir::Mutability::Mut) = *actual.kind() else {
                return false;
            };
            let ty::Adt(def, params) = *inner.kind() else {
                return false;
            };
            let signature = self.tcx.fn_sig(target).instantiate_identity().skip_normalization().skip_binder();
            def.did().is_local()
                && !def.has_dtor(self.tcx)
                && params.iter().all(|p| p.as_type().is_some_and(scalar))
                && self.tcx.opt_associated_item(target).and_then(|i| i.trait_item_def_id()).is_some()
                && matches!(self.tcx.generics_of(target).own_params.as_slice(), [p] if p.index as usize == index)
                && result_parts(self.tcx, signature.output()).is_some()
                && matches!(signature.inputs(),
                    [_, data] if matches!(data.kind(), ty::Param(p) if p.index as usize == index))
        };
        // Preserve Rust dispatch when erasure loses the implementor, or
        // when a generic local impl for a dependency struct has no concrete
        // Blood witness. Limit the latter to Copy structs over scalars so
        // recursive calls cannot grow the set of substitutions.
        let local_witness = |index: usize, arg: ty::GenericArg<'tcx>| {
            let Some(ty) = arg.as_type() else { return false };
            let Some(function) = self.program.functions.get(&Key::original(target)) else {
                return false;
            };
            function.traits.iter().any(|&(owner, param)| {
                if param as usize != index {
                    return false;
                }
                if !owner.is_local() {
                    // Keep the concrete reference for AsRef<OsStr>. The
                    // erased Blood trait can also require unrelated views.
                    if self.tcx.is_diagnostic_item(sym::AsRef, owner)
                        && let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
                        && (inner.is_str() || inner.ty_adt_def()
                            .is_some_and(|def| crate::types::is_unix_os_str(self.tcx, def.did())
                                || crate::types::is_unix_os_string(self.tcx, def.did())))
                        && self.tcx.param_env(target).caller_bounds().any(|clause| {
                            let Some(bound) = clause.as_trait_clause() else { return false };
                            let bound = bound.skip_binder();
                            bound.def_id() == owner && bound.self_ty().is_param(param)
                                && bound.trait_ref.args.type_at(1).ty_adt_def()
                                    .is_some_and(|def| crate::types::is_unix_os_str(self.tcx, def.did()))
                        })
                    {
                        return true;
                    }
                    return wide_int(ty) && self.tcx.is_diagnostic_item(sym::From, owner);
                }
                match ty.kind() {
                    ty::Ref(_, inner, hir::Mutability::Not) => scalar(*inner),
                    // A shared argument may forward the concrete receiver
                    // to a generic helper. Resolve its local trait methods
                    // on that same receiver, without expanding the set of
                    // receiver types through recursive substitutions.
                    ty::Adt(def, params) if def.did().is_local() && def.is_struct()
                        && !params.is_empty() && !ty.has_non_region_param()
                        && self.key.args.is_some()
                        && self.tcx.opt_associated_item(self.id).is_some_and(|item| item.is_method()) =>
                    {
                        normalized_signature(self.tcx, self.key).is_ok_and(|sig| {
                            sig.inputs().first().is_some_and(|input| input.peel_refs() == ty)
                        })
                            && normalized_signature(self.tcx, Key::original(target)).is_ok_and(|sig| {
                                sig.inputs().iter().any(|input| matches!(input.kind(),
                                    ty::Ref(_, inner, hir::Mutability::Not)
                                        if inner.is_param(param)))
                            })
                            && self.trait_bound_proven(owner, ty)
                    }
                    ty::Adt(def, params) if !def.did().is_local() && def.is_struct() => {
                        !params.is_empty()
                            && params.iter().all(|p| p.as_type().is_some_and(scalar))
                            && self.program.types.is_copy(ty)
                            && self.program.concrete_local_witness(owner, ty).is_none()
                    }
                    _ => wide_int(ty),
                }
            })
        };
        let slice_witness = |(index, arg): (usize, ty::GenericArg<'tcx>)| {
            arg.as_type().is_some_and(|ty| self.slice_witness(target, index, ty))
        };
        // Only the parameter with the Into bound can use this owned payload
        // representation. The same type may occur at another argument index.
        // opaque_error_conversion verifies the selected impl at the call site.
        let boxed_error = |index: usize, arg: ty::GenericArg<'tcx>| {
            let Some(actual) = arg.as_type() else { return false };
            self.tcx.param_env(target).caller_bounds().any(|clause| {
                let Some(bound) = clause.as_trait_clause().and_then(|b| b.no_bound_vars()) else {
                    return false;
                };
                bound.polarity == ty::ClausePolarity::Positive
                    && bound.self_ty().is_param(index as u32)
                    && self.tcx.is_diagnostic_item(sym::Into, bound.def_id())
                    && self.program.types.opaque_error_box(bound.trait_ref.args.type_at(1))
            }) && self.program.types.opaque_error_payload(actual).is_some()
        };
        let has_slice_witness = args.iter().enumerate().any(slice_witness);
        // Resolve projected dependency types while retaining the callback's
        // original binder. Its captured environment stays at the call site.
        if args.len() == self.tcx.generics_of(target).count()
            && let Some(function) = self.program.functions.get(&Key::original(target))
            && args.types().any(|ty| matches!(ty.kind(), ty::Closure(..)))
            && args.types().any(|ty| {
                ty.ty_adt_def().is_some_and(|def| !def.did().is_local())
                    && self.program.types.is_copy(ty)
            })
            && args.iter().enumerate().all(|(i, arg)| {
                match arg.as_type() {
                    Some(t) if matches!(t.kind(), ty::Closure(..)) => {
                        function.callables.contains_key(&(i as u32))
                    }
                    Some(t) => !t.has_non_region_param() && (supported(t) || local_witness(i, arg)),
                    None => arg.as_region().is_some(),
                }
            })
        {
            let identity = ty::GenericArgs::identity_for_item(self.tcx, target);
            let mixed = self.tcx.mk_args_from_iter(args.iter().enumerate().map(|(i, arg)| {
                if arg.as_type().is_some_and(|t| matches!(t.kind(), ty::Closure(..))) {
                    identity[i]
                } else {
                    arg
                }
            }));
            return Ok(Key {
                id: target,
                args: Some(self.tcx.erase_and_anonymize_regions(mixed)),
                array_views: 0,
            });
        }
        // Keep the function item in the Rust instance key. At the Blood
        // boundary only a directly invoked scalar callback is reified.
        let direct_item = |index: usize, arg: ty::GenericArg<'tcx>| {
            let Some(actual) = arg.as_type() else { return false };
            matches!(actual.kind(), ty::FnDef(..))
                && !actual.has_non_region_param()
                && !actual.has_escaping_bound_vars()
                && self.program.functions.get(&Key::original(target))
                    .is_some_and(|f| f.callables.contains_key(&(index as u32)))
                && crate::program::item_callback(&self.program.types, target, index as u32, actual)
                    .is_some()
        };
        // A fallible helper may return an arbitrary success type supplied
        // only by its caller. Keep that parameter in the callee's binder
        // and resolve the reader's local operations on the concrete type.
        if has_slice_witness && args.has_non_region_param()
            && let Ok(sig) = normalized_signature(self.tcx, Key::original(target))
            && let Some((success, _)) = result_parts(self.tcx, sig.output())
            && let ty::Param(param) = success.kind()
            && !sig.inputs().iter().any(|input| input.contains(success))
            && args.iter().enumerate().all(|(i, arg)| {
                arg.as_region().is_some() || i == param.index as usize || slice_witness((i, arg))
            })
        {
            let mut mixed = args.to_vec();
            mixed[param.index as usize] = success.into();
            return Ok(Key {
                id: target,
                args: Some(self.tcx.erase_and_anonymize_regions(self.tcx.mk_args(&mixed))),
                array_views: 0,
            });
        }
        if args.len() == self.tcx.generics_of(target).count()
            && args.iter().enumerate().all(|(index, a)| {
                a.as_type().is_some_and(supported)
                    || boxed_error(index, a)
                    || borrowed_iterator(index, a)
                    || stored_pointer(index, a)
                    || direct_item(index, a)
                    || (has_slice_witness
                        && (slice_witness((index, a)) || a.as_type().is_some_and(|t| t.is_unit())))
                    || loan_argument(index, a)
                    || local_witness(index, a)
                    || (trait_method && index == 0 && a.as_type().is_some_and(wide_int))
                    || a.as_region().is_some()
                    || a.as_const()
                        .is_some_and(|c| !c.has_non_region_param() && !c.has_escaping_bound_vars())
            })
        {
            let args = self.tcx.erase_and_anonymize_regions(args);
            // Fold equivalent constant expressions before naming or queuing
            // instances so that N and { N } share the same concrete key.
            let args = if args.consts().next().is_some() {
                self.tcx
                    .try_normalize_erasing_regions(
                        ty::TypingEnv::fully_monomorphized(),
                        ty::Unnormalized::new_wip(args),
                    )
                    .map_err(|_| "unevaluated const argument")?
            } else {
                args
            };
            Ok(Key {
                id: target,
                args: Some(args),
                array_views: 0,
            })
        } else {
            // Rust never specializes a generic body. When a finite concrete
            // key is not representable (often because a Vec-valued parameter
            // is mixed with type parameters), the original body is the
            // semantics-preserving fallback and does not grow the worklist.
            Ok(Key::original(target))
        }
    }

    // Unsize &U to &dyn Trait. U can itself be a reference with a
    // different trait implementation from the value it points to.
    pub(super) fn trait_receiver(actual: Ty<'tcx>) -> Result<Ty<'tcx>, String> {
        match *actual.kind() {
            ty::Ref(_, receiver, _) => Ok(receiver),
            _ => Err("unsupported trait object coercion".into()),
        }
    }

    pub(super) fn trait_object(&self, tr: DefId, receiver: Ty<'tcx>, value: &str) -> Code {
        let name = self.program.types.name(tr)?;
        let implementations = self.program.types.implementations.get(&tr);
        if !implementations.into_iter().flatten().any(|&imp| {
            self.tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization()
                == receiver
        }) {
            return Err(format!("missing dispatch variant for {receiver} in {name}"));
        }
        let concrete = self.ty(receiver)?;
        Ok(format!("{name}.As{concrete}({value})"))
    }

    pub(super) fn trait_bound_proven(&self, tr: DefId, actual: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        if self.tcx.generics_of(tr).count() != 1 {
            return false;
        }
        let infcx = self.tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            self.tcx,
            ObligationCause::dummy(),
            self.tcx.param_env(self.id),
            ty::TraitRef::new(self.tcx, tr, [actual]),
        );
        infcx.predicate_must_hold_modulo_regions(&obligation)
    }


    // Full solver proof for a callee trait requirement, including traits
    // with type parameters: recover the complete trait reference from the
    // callee predicates, instantiate it with the call-site arguments and
    // evaluate it in the caller param environment. When rustc proves the
    // bound there, it holds for every valid instantiation of the caller,
    // so requiring it in Blood constrains nothing.
    fn trait_bound_proven_full(
        &self,
        target: DefId,
        tr: DefId,
        index: u32,
        args: ty::GenericArgsRef<'tcx>,
    ) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        if self.tcx.generics_of(tr).count() == 1 {
            return false;
        }
        for clause in self.tcx.param_env(target).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            let bound = bound.skip_binder();
            if bound.def_id() != tr {
                continue;
            }
            let ty::Param(param) = bound.self_ty().kind() else {
                continue;
            };
            if param.index != index {
                continue;
            }
            let trait_ref = ty::EarlyBinder::bind(self.tcx, bound.trait_ref)
                .instantiate(self.tcx, args)
                .skip_normalization();
            // A higher-ranked reference cannot be submitted as a bare
            // obligation or propagated without its lifetime binder.
            if trait_ref.has_escaping_bound_vars() {
                return false;
            }
            let infcx = self.tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
            let obligation = Obligation::new(
                self.tcx,
                ObligationCause::dummy(),
                self.tcx.param_env(self.id),
                trait_ref,
            );
            let proven = infcx.predicate_must_hold_modulo_regions(&obligation);
            if proven {
                // Blood needs the bound in the caller signature: the witness
                // has to be available when the caller is itself instantiated.
                // The proof in the caller environment guarantees the bound
                // never rejects a valid instantiation. Record the instantiated
                // trait reference in caller terms: program.rs propagates it
                // along the call graph to a fixpoint and writes it into the
                // signatures, blocking any function whose requirement cannot
                // be written.
                self.propagated_refs.borrow_mut().push(trait_ref);
            }
            return proven;
        }
        false
    }

    // Vec<T> always dereferences to [T], even when T is a projection.
    // Keep references distinct: the Target of &Vec<T> is Vec<T>.
    fn forwarded_std_vec_deref(&self, tr: DefId, actual: Ty<'tcx>) -> bool {
        if self.tcx.lang_items().deref_trait() != Some(tr)
            || !actual.ty_adt_def().is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
            || !self.trait_bound_proven(tr, actual)
        {
            return false;
        }
        self.program.std_vec_deref_blanket.set(true);
        true
    }

    // String and &str both become Blood str. Only direct borrowed arguments
    // can be cloned here: moving a container may invalidate other shared data.
    fn string_substitution(
        &self,
        actual: Ty<'tcx>,
        declared: &[Ty<'tcx>],
        index: u32,
        borrowed_text: &mut Vec<u32>,
    ) -> Result<(), String> {
        if crate::types::shared_str(actual) {
            if declared.iter().any(|input| {
                !matches!(input.kind(), ty::Param(_))
                    && input.walk().filter_map(|part| part.as_type()).any(|ty| {
                        matches!(ty.kind(), ty::Param(p) if p.index == index)
                    })
            }) {
                return Err("standard trait witness".into());
            }
            borrowed_text.push(index);
        } else if !actual
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String))
        {
            return Err("standard trait witness".into());
        }
        Ok(())
    }

    fn into_string_bound(&self, target: DefId, owner: DefId, index: u32) -> bool {
        let tcx = self.tcx;
        let mut found = false;
        for clause in tcx.param_env(target).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else {
                continue;
            };
            let bound = bound.skip_binder();
            if bound.def_id() != owner
                || !matches!(bound.self_ty().kind(), ty::Param(param) if param.index == index)
            {
                continue;
            }
            if !bound
                .trait_ref
                .args
                .type_at(1)
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
            {
                return false;
            }
            found = true;
        }
        // The alternative trait shape requires a distinct operation for
        // each destination. Identity alone cannot implement those methods.
        found && self.program.types.encodes_trait_type_parameters(owner)
    }

    pub(crate) fn caller_param_has_trait(&self, index: u32, tr: DefId) -> bool {
        self.tcx.param_env(self.id).caller_bounds().any(|clause| {
            let Some(bound) = clause.as_trait_clause() else {
                return false;
            };
            let bound = bound.skip_binder();
            matches!(bound.self_ty().kind(), ty::Param(owner) if owner.index == index)
                && crate::types::trait_includes(self.tcx, bound.def_id(), tr)
        })
    }

    // The generated Fuse witness is structural: `Fuse<I>: Iterator` is
    // available when the inner iterator witness is available. Only cloning
    // the adapter itself requires Clone on the iterator.
    // The synthetic Iterator trait also carries item operations in ports that
    // use them, so the caller is strengthened with the corresponding item
    // bound after lowering.
    fn structural_fuse_forwarded(&self, tr: DefId, ty: Ty<'tcx>) -> bool {
        if !crate::types::is_std_iter_fuse(self.tcx, ty) {
            return false;
        }
        let ty::Adt(_, args) = ty.kind() else {
            return false;
        };
        let ty::Param(param) = args.type_at(0).peel_refs().kind() else {
            return false;
        };
        let iterator = self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
            && self.caller_param_has_trait(param.index, tr);
        let clone = self.tcx.is_lang_item(tr, crate::LangItem::Clone)
            && self.caller_param_has_trait(param.index, tr);
        if iterator {
            self.fused_iterator_params.borrow_mut().insert(param.index);
        }
        iterator || clone
    }

    // A custom Rust Ord implementation can reverse the natural ordering.
    // Only forward parameters with the same bound or use built-in scalar order.
    // Types whose `<` in Blood is the `Ord` Rust uses.
    pub(super) fn blood_ordered(&self, ty: Ty<'tcx>) -> bool {
        if let ty::Tuple(fields) = ty.kind() {
            return fields.len() >= 2
                && fields.iter().all(|field| !wide_int(field) && self.blood_ordered(field));
        }
        // Shared snapshots compare by the value of the referent.
        if let ty::Ref(_, inner, hir::Mutability::Not) = ty.kind()
            && !wide_int(*inner)
            && self.program.types.snapshot_cloneable_data(*inner)
        {
            return self.blood_ordered(*inner);
        }
        matches!(ty.kind(), ty::Param(p)
            if self.program.functions[&self.key].ordered.contains(&p.index))
            || ty.is_integral()
            || ty.is_char()
            || ty.is_bool()
            || ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), LangItem::String))
    }

    fn check_ordering(&self, key: Key<'tcx>, args: ty::GenericArgsRef<'tcx>) -> Result<(), String> {
        let target = key.id;
        let Some(function) = self.program.functions.get(&key) else {
            return Ok(());
        };
        // An opaque result passed on to a generic function has no named
        // projection for forwarding bounds (even when it implements Copy).
        if args.types().any(|arg| crate::types::contains_opaque_trait_return(self.tcx, arg)) {
            return Err("opaque trait method return".into());
        }
        // A partial instance can discharge a method through its concrete
        // receiver even when the original generic needs a witness.
        self.propagation_edges.borrow_mut().push((key, args));
        for &(tr, index) in &function.traits {
            let arg = args.get(index as usize).and_then(|a| a.as_type());
            let forwarded = arg.is_some_and(|arg| {
                matches!(arg.kind(), ty::Param(p)
                    if self.program.functions[&self.key].traits.contains(&(tr, p.index)))
                    || projection_has_trait(self.tcx, arg, tr)
                    || !arg.has_non_region_param()
                    || (matches!(arg.peel_refs().kind(), ty::Param(_) | ty::Alias(..))
                        && (self.trait_bound_proven(tr, arg)
                            || self.trait_bound_proven_full(target, tr, index, args)))
                    || (!function.component_ops.is_empty() && self.component_type(tr, arg).is_some())
                    || structural_trait_implementation(self.tcx, tr, arg)
                    || self.structural_fuse_forwarded(tr, arg)
                    || matches!(arg.kind(), ty::Param(param)
                        if self.tcx.param_env(self.id).caller_bounds().any(|clause| {
                            let Some(bound) = clause.as_trait_clause() else {
                                return false;
                            };
                            let bound = bound.skip_binder();
                            matches!(bound.self_ty().kind(), ty::Param(owner) if owner.index == param.index)
                                && crate::types::trait_includes(self.tcx, bound.def_id(), tr)
                        }))
                    || matches!(arg.kind(), ty::Alias(..)
                        if self.tcx.param_env(self.id).caller_bounds().any(|clause| {
                            let Some(bound) = clause.as_trait_clause() else {
                                return false;
                            };
                            let bound = bound.skip_binder();
                            bound.self_ty() == arg
                                && crate::types::trait_includes(self.tcx, bound.def_id(), tr)
                        }))
                    || self.forwarded_std_vec_deref(tr, arg)
            });
            if !forwarded {
                return Err("unresolved trait argument".into());
            }
            if let Some(arg) = arg
                && arg.has_non_region_param()
                && (self.tcx.is_diagnostic_item(sym::IntoIterator, tr)
                    || projected_receiver_bound(self.tcx, arg, tr))
                && self.trait_bound_proven(tr, arg)
            {
                // Neither blanket impls nor bounds on associated types of
                // generic traits are implicit on Blood's synthetic parameters.
                self.propagated_refs
                    .borrow_mut()
                    .push(ty::TraitRef::new(self.tcx, tr, [arg]));
            }
        }
        for &index in &function.copies {
            let Some(arg) = args.get(index as usize).and_then(|a| a.as_type()) else {
                return Err("unresolved copy argument".into());
            };
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            let caller = &self.program.functions[&self.key];
            let generated_copy = match arg.kind() {
                ty::Param(param) => caller.copies.contains(&param.index),
                ty::Alias(_, alias)
                    if let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind
                        && let ty::Param(owner) = alias.args.type_at(0).kind() =>
                {
                    caller
                        .projection_copies
                        .contains(&crate::types::projection_name(self.tcx, owner.name, assoc))
                }
                _ => false,
            };
            if arg.has_non_region_param()
                && !generated_copy
                && !self.tcx.type_is_copy_modulo_regions(env, arg)
            {
                return Err("unresolved copy argument".into());
            }
        }
        for &index in &function.ordered {
            let Some(arg) = args.get(index as usize).and_then(|a| a.as_type()) else {
                return Err("unresolved ordering argument".into());
            };
            // A generic Ord operation sees the two limbs of a wide integer,
            // not Rust's signed or unsigned integer comparison.
            if !self.blood_ordered(arg) || wide_int(arg) {
                return Err(format!("unsupported ordering for {arg}"));
            }
        }
        Ok(())
    }

    pub(super) fn closure_literal(&mut self, expr: &'tcx Expr<'tcx>, expected_moves: Option<&[bool]>) -> Code {
        self.closure_literal_shape(expr, expected_moves, false)
    }

    fn closure_uses_try(value: &'tcx Expr<'tcx>) -> bool {
        #[derive(Default)]
        struct TryScan(bool);
        impl<'tcx> hir::intravisit::Visitor<'tcx> for TryScan {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                if matches!(expr.kind, E::Match(_, _, hir::MatchSource::TryDesugar(_))) {
                    self.0 = true;
                }
                hir::intravisit::walk_expr(self, expr);
            }
        }
        let mut tries = TryScan::default();
        hir::intravisit::Visitor::visit_expr(&mut tries, value);
        tries.0
    }

    // A captureless closure with a concrete scalar ABI can be stored as a
    // Blood `fn` value. Unlike iterator callback inlining, that real closure
    // gives `return` and Option `?` the closure-local meaning Rust has.
    pub(super) fn stored_closure_value(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, String)>, String> {
        let E::Closure(closure) = expr.kind else {
            return Ok(None);
        };
        if !self.tcx.closure_captures(closure.def_id).is_empty() {
            return Ok(None);
        }
        let body = self.tcx.hir_body(closure.body);
        if body.params.is_empty() || !Self::closure_uses_try(body.value) {
            return Ok(None);
        }
        let mut input_types = Vec::new();
        for param in body.params {
            let ty = self.check.pat_ty(param.pat);
            if !ty.is_primitive() || wide_int(ty) || ty.has_non_region_param() {
                return Ok(None);
            }
            input_types.push(self.ty(ty)?);
        }
        let ty::Closure(_, parts) = self.check.expr_ty(expr).kind() else {
            return Ok(None);
        };
        let output = parts.as_closure().sig().output().skip_binder();
        let ty::Adt(def, args) = output.kind() else {
            return Ok(None);
        };
        if !self.tcx.is_lang_item(def.did(), crate::LangItem::Option) {
            return Ok(None);
        }
        let payload = args.type_at(0);
        if payload.has_non_region_param() || self.program.types.borrowed(payload) {
            return Ok(None);
        }
        let output = self.ty(output)?;
        let value = self.closure_literal_shape(expr, None, true)?;
        Ok(Some((
            format!("fn({}) -> {output}", input_types.join(", ")),
            value,
        )))
    }

    // A synchronous unit fold can reborrow disjoint tuple fields. The
    // aliases already denote their original places. Require a complete
    // transfer of each owned row, with no implicit drops or moved captures.
    pub(super) fn tuple_fold_body(
        &self,
        expr: &'tcx Expr<'tcx>,
        item: Ty<'tcx>,
    ) -> Result<&'tcx hir::Body<'tcx>, String> {
        let E::Closure(closure) = expr.kind else { return Err("fold callback".into()) };
        let body = self.tcx.hir_body(closure.body);
        let [acc, row] = body.params else { return Err("fold arguments".into()) };
        let PatKind::Tuple(fields, rest) = row.pat.kind else { return Err("fold row".into()) };
        if self.check.pat_ty(row.pat) != item
            || rest.as_opt_usize().is_some()
            || !matches!(acc.pat.kind, PatKind::Tuple([], _) | PatKind::Wild)
        {
            return Err("fold tuple pattern".into());
        }
        let mut pending = HashSet::new();
        for field in fields {
            let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = field.kind else {
                return Err("borrowed or discarded row element".into());
            };
            pending.insert(key);
        }
        let mut targets = HashSet::new();
        for capture in self.tcx.closure_captures(closure.def_id) {
            let key = capture.get_root_variable();
            let reborrow = matches!(
                capture.info.capture_kind,
                ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable | ty::BorrowKind::UniqueImmutable)
            );
            if !reborrow || !matches!(capture.place.base_ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                || !self.aliases.contains_key(&key)
                || !self.bindings.contains_key(&key)
            {
                return Err("unproven mutable fold capture".into());
            }
            targets.insert(key);
        }
        let E::Block(block, _) = body.value.kind else { return Err("fold block".into()) };
        let statements = block.stmts.iter().map(|stmt| match stmt.kind {
            StmtKind::Semi(e) | StmtKind::Expr(e) => Ok(e),
            _ => Err("fold statement"),
        });
        for call in statements.chain(block.expr.map(Ok)) {
            let call = call?;
            let E::MethodCall(_, receiver, args, _) = call.kind else {
                return Err("fold operation".into());
            };
            let method = self.check.type_dependent_def_id(call.hir_id).ok_or("fold method")?;
            let (field, _) = crate::types::extend_singleton(self.tcx, &self.check, method, args)
                .ok_or("unproven fold extension")?;
            if !targets.contains(&self.expr_local(receiver).ok_or("fold receiver")?)
                || !pending.remove(&self.expr_local(field).ok_or("fold field")?)
            {
                return Err("fold transfer".into());
            }
        }
        if !pending.is_empty() {
            return Err("incomplete fold transfer".into());
        }
        Ok(body)
    }

    pub(super) fn tuple_fold_literal(&mut self, expr: &'tcx Expr<'tcx>, item: Ty<'tcx>) -> Code {
        let body = self.tuple_fold_body(expr, item)?;
        self.closure_literal_body(expr, body, Some(&[true, true]), ClosureForm::TupleFold)
    }

    // A callback can write through a captured slice parameter without
    // copying its storage. Allow only builtin projections and a scalar
    // supplied by the callback, so no reference can escape the assignment.
    fn slice_store_capture(
        &self,
        capture: &ty::CapturedPlace<'tcx>,
        body: &'tcx hir::Body<'tcx>,
    ) -> bool {
        let key = capture.get_root_variable();
        if !matches!(capture.info.capture_kind,
            ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable | ty::BorrowKind::UniqueImmutable))
            || !matches!(capture.place.base_ty.kind(),
                ty::Ref(_, inner, hir::Mutability::Mut) if inner.is_slice())
            || !self.id.is_local()
            || !self.tcx.hir_body_owned_by(self.id.expect_local()).params.iter()
                .any(|arg| matches!(arg.pat.kind, PatKind::Binding(_, id, _, None) if id == key))
        {
            return false;
        }
        let E::Assign(mut place, value, _) = body.value.kind else {
            return false;
        };
        let parameter = |expr: &Expr<'tcx>| {
            self.expr_local(expr).is_some_and(|id| body.params.iter().any(|arg| {
                matches!(arg.pat.kind, PatKind::Binding(hir::BindingMode::NONE, param, _, None) if param == id)
            }))
        };
        if !parameter(value) || !self.check.expr_ty(value).is_primitive()
            || !self.check.expr_adjustments(value).is_empty()
        {
            return false;
        }
        loop {
            match place.kind {
                E::Field(base, _) if self.check.expr_adjustments(base).is_empty() => place = base,
                E::Index(base, index, _)
                    if self.check.expr_ty(index) == self.tcx.types.usize
                        && (parameter(index) || matches!(index.kind, E::Lit(_))) =>
                {
                    if self.expr_local(base) == Some(key) {
                        return self.check.expr_ty(base) == self.check.instantiate(capture.place.base_ty);
                    }
                    if !matches!(self.check.expr_ty(base).kind(), ty::Array(..)) {
                        return false;
                    }
                    place = base;
                }
                _ => return false,
            }
        }
    }

    fn closure_literal_shape(&mut self, expr: &'tcx Expr<'tcx>, expected_moves: Option<&[bool]>, bare: bool) -> Code {
        let E::Closure(closure) = expr.kind else {
            return Err("function value is not a closure".into());
        };
        let body = self.tcx.hir_body(closure.body);
        // A reborrow of a static object may appear as a dereference projection
        // in the capture list. Only a direct static parameter can be returned
        // this way. Cloning the handle keeps the original object identity.
        if body.params.is_empty()
            && let E::Path(ref path) = body.value.kind
            && let Res::Local(binding) = self.check.qpath_res(path, body.value.hir_id)
            && let Some(index) = self
                .tcx
                .hir_body_owned_by(self.id.expect_local())
                .params
                .iter()
                .position(|arg| arg.pat.hir_id == binding)
            && let Some(&ty) = normalized_signature(self.tcx, Key::original(self.id))?
                .inputs()
                .get(index)
            && self.program.types.static_handle(ty).is_some()
            && self
                .program
                .types
                .handle_trait(self.check.expr_ty_adjusted(body.value))
                == dynamic(ty)
        {
            let value = self.expr(body.value)?;
            return Ok(format!("{{ () -> {} => ({value}).clone() }}", self.ty(ty)?));
        }
        for capture in self.tcx.closure_captures(closure.def_id) {
            if self.slice_store_capture(capture, body) {
                continue;
            }
            if !capture.place.projections.is_empty() {
                return Err("unsupported closure capture".into());
            }
            let capture_ty = self.check.instantiate(capture.place.base_ty);
            let supported = match capture.info.capture_kind {
                ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable) => {
                    self.program.types.cloneable_data(capture_ty)
                }
                ty::UpvarCapture::ByRef(ty::BorrowKind::Mutable) => {
                    (capture_ty.is_primitive() && !wide_int(capture_ty))
                        || matches!(capture_ty.kind(), ty::Param(param)
                            if self.program.functions[&self.key]
                                .callables
                                .contains_key(&param.index))
                }
                // Moving a Copy capture duplicates only the small value. A
                // captured shared reference copies the reference rather than
                // invoking Clone, but Blood erases that reference as a value
                // snapshot. The referent therefore has to be immutable,
                // destructor-inert snapshot data; otherwise an interior or
                // mutable alias could observe a different value at the call.
                ty::UpvarCapture::ByValue => {
                    self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        capture.place.base_ty,
                    ) && self
                        .program
                        .types
                        .snapshot_cloneable_data(capture_ty)
                }
                _ => false,
            };
            if !supported {
                return Err("unsupported closure capture".into());
            }
        }
        let form = if bare { ClosureForm::Bare } else { ClosureForm::Typed };
        self.closure_literal_body(expr, body, expected_moves, form)
    }

    fn closure_literal_body(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        body: &'tcx hir::Body<'tcx>,
        expected_moves: Option<&[bool]>,
        form: ClosureForm,
    ) -> Code {
        let bare = form == ClosureForm::Bare;
        let ty::Closure(_, parts) = self.check.expr_ty(expr).kind() else {
            return Err("function value type".into());
        };
        let sig = parts.as_closure().sig();
        let output = sig.output().skip_binder();
        if !bare
            && (output.is_ref() || result_parts(self.tcx, output).is_some())
            && let E::Closure(closure) = expr.kind
            && !self.tcx.closure_captures(closure.def_id).is_empty()
        {
            return Err("capturing callback with borrowed or fallible output".into());
        }
        if !bare && Self::closure_uses_try(body.value) {
            let option = output
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::Option));
            if !option {
                return Err("try operator in function closure".into());
            }
        }
        let outer = self.bindings.clone();
        let mut parameters = Vec::new();
        let mut prologue = Vec::new();
        for (param_index, param) in body.params.iter().enumerate() {
            let ty = self.check.pat_ty(param.pat);
            let mapped = self.ty(ty)?;
            let consume = expected_moves
                .and_then(|moves| moves.get(param_index).copied())
                .unwrap_or(!ty.is_ref() && !self.program.types.is_copy(ty));
            let parameter = if let PatKind::Binding(mode, key, _, None) = param.pat.kind {
                let name = self.local_name(key);
                let (parameter, local) = if mode == hir::BindingMode::MUT {
                    let parameter = format!("{name}_input");
                    prologue.push(format!("let {name}: {mapped} = {parameter}"));
                    (parameter, name)
                } else {
                    (name.clone(), name)
                };
                self.bindings.insert(key, local);
                parameter
            } else {
                let parameter = format!(
                    "baClosureParam{}_{}",
                    param_index,
                    expr.hir_id.local_id.as_u32()
                );
                if form == ClosureForm::TupleFold && param_index == 1 {
                    let pat = self.tuple_binding(param.pat, false)?;
                    prologue.push(format!("let {pat} = move {parameter}"));
                } else if let Err(error) = self.bind_pattern(param.pat, &parameter, &mut prologue) {
                    self.bindings = outer;
                    return Err(error);
                }
                parameter
            };
            if bare {
                parameters.push(parameter);
            } else {
                let consume = if consume { "move " } else { "" };
                parameters.push(format!("{consume}{parameter}: {mapped}"));
            }
        }
        let previous = self.in_closure;
        let previous_output = self.closure_output;
        let writebacks = self.writebacks.len();
        self.in_closure = true;
        self.closure_output = Some(output);
        let result = self.expr(body.value);
        self.in_closure = previous;
        self.closure_output = previous_output;
        self.bindings = outer;
        if self.writebacks.len() != writebacks {
            return Err("closure writeback".into());
        }
        let mut result = result?;
        if !prologue.is_empty() {
            prologue.push(result);
            result = block(&prologue);
        }
        if bare {
            return Ok(format!("{{ {} => {} }}", parameters.join(", "), result));
        }
        let output = if form == ClosureForm::SliceSnapshot {
            let ty = self.slice_callback_output(output)?;
            result = format!("match ({result}) {{ .Ok(baView) => {ty}.Ok(baView.to_vec()), .Err(baErr) => {ty}.Err(baErr) }}");
            ty
        } else {
            self.ty(output)?
        };
        Ok(format!("{{ ({}) -> {output} => {result} }}", parameters.join(", ")))
    }

    pub(super) fn scalar_constructor(&self, id: DefId, sig: ty::FnSig<'tcx>, item: &str) -> Code {
        if !matches!(sig.inputs(), [ty] if ty.is_primitive() && !wide_int(*ty))
            || !self.plain_copy_data(sig.output())
        {
            return Err("unsupported constructor callback".into());
        }
        self.tuple_constructor(id, sig.output(), item)
    }

    pub(super) fn tuple_constructor(&self, id: DefId, output: Ty<'tcx>, item: &str) -> Code {
        let mut name = self.constructor_ty(output)?;
        let parent = self.tcx.parent(id);
        if self.tcx.def_kind(parent) == DefKind::Variant {
            name.push('.');
            name.push_str(&ident(self.tcx.item_name(parent)));
        }
        Ok(format!("{name} {{ field0: {item} }}"))
    }

    fn slice_callback_output(&self, output: Ty<'tcx>) -> Code {
        let (success, error) = result_parts(self.tcx, output)
            .ok_or("expected fallible slice callback")?;
        if !crate::types::shared_slice(success) {
            return Err("unsupported slice callback".into());
        }
        let owned = self.program.types.snapshot_type(success)?;
        Ok(format!("std.Result<{owned}, {}>", self.ty(error)?))
    }

    pub(super) fn function_value(&mut self, arg: &'tcx Expr<'tcx>, expected_moves: Option<&[bool]>) -> Code {
        self.callback_value(arg, expected_moves, false)
    }

    fn callback_value(&mut self, arg: &'tcx Expr<'tcx>, expected_moves: Option<&[bool]>, slice_snapshot: bool) -> Code {
        let mut value = arg;
        while let E::Use(inner, _) | E::DropTemps(inner) = value.kind {
            value = inner;
        }
        if slice_snapshot {
            if let E::Closure(closure) = value.kind {
                return self.closure_literal_body(
                    value, self.tcx.hir_body(closure.body), expected_moves, ClosureForm::SliceSnapshot,
                );
            }
            // Only an ordinary function item reaches the checked Result
            // adapter below. Pointer and trait dispatch can bypass it.
            if !matches!(self.check.expr_ty(value).kind(), ty::FnDef(id, _)
                if id.is_local() && self.tcx.def_kind(*id) == DefKind::Fn)
            {
                return Err("unproven slice callback representation".into());
            }
        }
        // A variable already holding a function-pointer value passes through
        // unchanged: blood fn values are first-class once bound.
        if matches!(self.check.expr_ty(value).kind(), ty::FnPtr(..)) {
            return self.expr(value);
        }
        if matches!(value.kind, E::Closure(_)) {
            return self.closure_literal(value, expected_moves);
        }
        if let E::Path(ref path) = value.kind
            && let Res::Local(key) = self.check.qpath_res(path, value.hir_id)
            && let Some(&closure) = self.local_closures.get(&key)
        {
            return self.closure_literal(closure, expected_moves);
        }
        if let ty::Param(param) = self.check.expr_ty(value).peel_refs().kind()
            && matches!(value.kind, E::Path(_))
            && self.program.functions[&self.key]
                .callables
                .contains_key(&param.index)
        {
            return self.expr(value);
        }
        if let ty::FnDef(id, generic_args) = *self.check.expr_ty(value).kind() {
            // Looking up an item by DefId must not discard evaluation of
            // an expression such as `{ log.push(1); transform }`.
            if !matches!(value.kind, E::Path(_)) {
                return Err("effectful function item argument".into());
            }
            let mut id = id;
            let mut fn_args = generic_args.skip_binder();
            if let Some(tr) = self.tcx.trait_of_assoc(id)
                && self.tcx.opt_associated_item(id).is_some_and(|item| !item.is_method())
                && !track_caller(self.tcx, id)
            {
                if let Some(result) = self.static_trait_function_value(
                    value, tr, id, fn_args, expected_moves,
                ) {
                    return result;
                }
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                if let Ok(Some(instance)) = ty::Instance::try_resolve(self.tcx, env, id, fn_args)
                    && matches!(instance.def, ty::InstanceKind::Item(_))
                    && instance.def_id().is_local()
                    && instance.def_id() != id
                    && self.tcx.generics_of(instance.def_id()).count() == 0
                    && !instance.args.has_non_region_param()
                    && !instance.args.has_escaping_bound_vars()
                {
                    id = instance.def_id();
                    fn_args = instance.args;
                }
            }
            if id.is_local()
                && matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
                && fn_args.is_empty()
                && matches!(value.kind, E::Path(_))
            {
                let sig = normalized_signature(self.tcx, Key::original(id))?;
                let body = self.scalar_constructor(id, sig, "baCallback0")?;
                let input = self.ty(sig.inputs()[0])?;
                let output = self.ty(sig.output())?;
                let mode = if expected_moves == Some(&[true]) {
                    "move "
                } else {
                    ""
                };
                return Ok(format!(
                    "{{ ({mode}baCallback0: {input}) -> {output} => {body} }}"
                ));
            }
            if matches!(self.tcx.def_kind(id), DefKind::Ctor(..))
                && self
                    .tcx
                    .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionSome)
            {
                let sig = self
                    .tcx
                    .fn_sig(id)
                    .instantiate(self.tcx, fn_args)
                    .skip_binder();
                if let [input] = sig.inputs() {
                    let input = self.ty(*input)?;
                    let output = self.ty(sig.output())?;
                    return Ok(format!(
                        "{{ (move baCallback0: {input}) -> {output} => {output}.Some(baCallback0) }}"
                    ));
                }
                return Err("unsupported function callback".into());
            }
            if self.tcx.item_name(id).as_str() == "cmp"
                && self
                    .tcx
                    .trait_of_assoc(id)
                    .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::Ord, tr))
            {
                let sig = self
                    .tcx
                    .fn_sig(id)
                    .instantiate(self.tcx, fn_args)
                    .skip_binder();
                let [left_ty, right_ty] = sig.inputs() else {
                    return Err("unsupported function callback".into());
                };
                if !self.blood_ordered(left_ty.peel_refs()) {
                    return Err(format!("unsupported ordering for {}", left_ty.peel_refs()));
                }
                let (left, right, output) = (
                    self.ty(*left_ty)?,
                    self.ty(*right_ty)?,
                    self.ty(sig.output())?,
                );
                return Ok(format!(
                    "{{ (baCallback0: {left}, baCallback1: {right}) -> {output} => if baCallback0 < baCallback1 {{ {output}.Less }} else if baCallback0 > baCallback1 {{ {output}.Greater }} else {{ {output}.Equal }} }}"
                ));
            }
            let key = if fn_args.iter().all(|arg| arg.as_region().is_some()) {
                Key::original(id)
            } else {
                if !id.is_local() || fn_args.has_non_region_param() || fn_args.has_escaping_bound_vars() {
                    return Err("unsupported function callback".into());
                }
                let key = self.call_key(id, fn_args)?;
                if key.is_original() || key.is_partial() {
                    return Err("unsupported function callback".into());
                }
                key
            };
            let Some(function) = self.program.functions.get(&key) else {
                if !key.is_original() && self.program.functions.contains_key(&Key::original(id)) {
                    self.request = Some(key);
                }
                return Err("unsupported function callback".into());
            };
            // A fallible target is not a rejection on its own: the wrapper
            // below captures the channel into the std.Result value ABI. Any
            // other effect — mutation, foreign needs — still cannot cross a
            // function value.
            if !id.is_local()
                || function.todo.is_some()
                || !function.effects.mutable.is_empty()
                || !function.effects.needs.is_empty()
                || (!function.effects.fails.is_empty() && function.error.is_none())
                || function.caller_context.is_some()
            {
                return Err("unsupported function callback".into());
            }
            let sig = normalized_signature(self.tcx, key)?;
            let inputs = sig.inputs();
            if slice_snapshot && function.error.is_none() {
                return Err("unsupported slice callback channel".into());
            }
            self.calls.push(Call {
                target: key,
                handles_error: true,
                origins: vec![None; inputs.len()],
            });
            let mismatch = expected_moves.is_some_and(|moves| {
                moves
                    .iter()
                    .enumerate()
                    .take(inputs.len())
                    .any(|(index, consume)| {
                        *consume && self.program.types.is_copy(inputs[index].peel_refs())
                    })
            });
            if !mismatch && function.error.is_none() {
                return Ok(function.name.clone());
            }
            let mut parameters = Vec::new();
            let mut forwarded = Vec::new();
            for (index, ty) in inputs.iter().enumerate() {
                let name = format!("baCallback{index}");
                let consume = expected_moves
                    .and_then(|moves| moves.get(index).copied())
                    .unwrap_or(false);
                parameters.push(format!(
                    "{}{name}: {}",
                    if consume { "move " } else { "" },
                    self.ty(*ty)?
                ));
                forwarded.push(if consume && self.program.types.is_copy(ty.peel_refs()) {
                    name
                } else if function.owned.contains(&index) {
                    format!("move {name}")
                } else {
                    name
                });
            }
            if function.error.is_some() {
                // The fail channel cannot cross a function value: capture it
                // and convert the nominal error wrapper back into the Rust
                // error payload the std.Result value ABI declares.
                let (output, payload) = if slice_snapshot {
                    (self.slice_callback_output(sig.output())?, "baCbOk.to_vec()")
                } else {
                    (self.ty(sig.output())?, "baCbOk")
                };
                return Ok(format!(
                    "{{ ({}) -> {output} => match (try {}({})) {{ .Ok(baCbOk) => {output}.Ok({payload}), .Err(baCbErr) => {output}.Err(baCbErr.value) }} }}",
                    parameters.join(", "),
                    function.name,
                    forwarded.join(", ")
                ));
            }
            return Ok(format!(
                "{{ ({}) -> {} => {}({}) }}",
                parameters.join(", "),
                self.ty(sig.output())?,
                function.name,
                forwarded.join(", ")
            ));
        }
        Err("unsupported function callback".into())
    }

    pub(super) fn rc_address(&mut self, binding: hir::HirId) -> Code {
        let name = self.rc_identity_token(binding)?.to_owned();
        self.expose_rc_address(&name)
    }

    pub(super) fn expose_rc_address(&mut self, name: &str) -> Code {
        // The provider must expose the real Rc data address on this call.
        // Identity tokens alone are only meaningful under equality.
        let service = "BaRcAddress";
        if self.unique_local(service.into()) != service {
            return Err("shadowed Rc address provider".into());
        }
        let code = format!("{service}.expose({name}.token)");
        self.program
            .types
            .witness_declarations
            .borrow_mut()
            .entry(service.into())
            .or_insert_with(|| {
                format!("pub service {service} {{\n    fn expose(token: u64) -> u64;\n}}")
            });
        self.effects.needs.insert(service.into());
        Ok(code)
    }

    fn rc_identity_token(&self, binding: hir::HirId) -> Result<&str, String> {
        let params = &self.program.functions[&self.key].params;
        self.origins
            .get(&binding)
            .and_then(|&i| params.get(i))
            .filter(|(_, ty)| ty == crate::types::views::RC_IDENTITY)
            .map(|(name, _)| name.as_str())
            .ok_or_else(|| "missing Rc identity".into())
    }

    // A wrapper taking T by value may be called with &U. Reuse its body
    // under a read convention only for a single shared method dispatch.
    // Unit constructor arguments are independent of the substitution.
    fn shared_dispatch(
        &self,
        key: Key<'tcx>,
        site: ty::GenericArgsRef<'tcx>,
        inner: Ty<'tcx>,
    ) -> Option<()> {
        let tcx = self.tcx;
        let ty::Param(param) = inner.kind() else {
            return None;
        };
        let local = key.id.as_local()?;
        let body = tcx.hir_body_owned_by(local);
        let [input] = body.params else { return None };
        let PatKind::Binding(hir::BindingMode::NONE, binding, _, None) = input.pat.kind else {
            return None;
        };
        let E::Block(block, None) = body.value.kind else {
            return None;
        };
        let call = block.expr?;
        let E::MethodCall(_, receiver, args, _) = call.kind else {
            return None;
        };
        let check = tcx.typeck(local);
        if !block.stmts.is_empty()
            || !matches!(receiver.kind, E::Path(ref path) if check.qpath_res(path, receiver.hir_id) == Res::Local(binding))
            || !matches!(check.expr_ty(receiver).kind(), ty::Param(p) if p.index == 0)
            || !matches!(check.expr_ty_adjusted(receiver).kind(), ty::Ref(_, t, hir::Mutability::Not) if *t == check.expr_ty(receiver))
            || args.iter().any(|arg| {
                !matches!(arg.kind, E::Path(ref path)
                if matches!(check.qpath_res(path, arg.hir_id), Res::Def(DefKind::Ctor(..), _))
                && !check.expr_ty(arg).has_non_region_param())
            })
            || check.expr_ty(call).has_non_region_param()
            || check.expr_ty(call) != check.expr_ty_adjusted(call)
        {
            return None;
        }
        let method = check.type_dependent_def_id(call.hir_id)?;
        let owner = tcx.trait_of_assoc(method)?;
        let method_site = check.node_args(call.hir_id);
        if tcx.generics_of(owner).count() != 1
            || method_site.type_at(0) != check.expr_ty(receiver)
            || method_site
                .iter()
                .skip(1)
                .any(|arg| arg.has_non_region_param())
            || !self.caller_param_has_trait(param.index, owner)
            || !self.program.functions[&self.key]
                .traits
                .contains(&(owner, param.index))
        {
            return None;
        }
        let subst = ty::EarlyBinder::bind(tcx, method_site)
            .instantiate(tcx, site)
            .skip_normalization();
        let (implementation, bindings) = self.resolved(method, subst);
        if implementation == method || !tcx.is_mir_available(implementation) {
            return None;
        }
        let expected =
            tcx.mk_args_from_iter(std::iter::once(inner.into()).chain(subst.iter().skip(1)));
        self.transparent_reference_impl(
            tcx.optimized_mir(implementation),
            bindings,
            method,
            expected,
        )
    }

    pub(super) fn builtin_read(check: &TypeckResults<'tcx>, expr: &Expr<'tcx>) -> bool {
        check.expr_adjustments(expr).iter().all(|adjustment| {
            matches!(
                adjustment.kind,
                Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_)
            )
        })
    }

    // Self alone cannot distinguish Borrow<[T]> from Borrow<Vec<T>>.
    // Check every bound on this rustc parameter after substitution.
    fn borrows_slice(
        &self,
        owner: DefId,
        target: DefId,
        site: ty::GenericArgsRef<'tcx>,
        index: u32,
        element: Ty<'tcx>,
    ) -> bool {
        let tcx = self.tcx;
        let mut found = false;
        for clause in tcx.param_env(target).caller_bounds() {
            let Some(bound) = clause.as_trait_clause().map(|b| b.skip_binder()) else {
                continue;
            };
            if bound.def_id() == owner
                && matches!(bound.self_ty().kind(), ty::Param(p) if p.index == index)
            {
                let target = ty::EarlyBinder::bind(tcx, bound.trait_ref.args.type_at(1))
                    .instantiate(tcx, site)
                    .skip_normalization();
                if target != Ty::new_slice(tcx, element) {
                    return false;
                }
                found = true;
            }
        }
        found
    }

    // For holder.field().observe(), keep the field as a place through
    // the shared call. This avoids copying unrelated generic parameters
    // of the holder just to satisfy the getter's standalone signature.
    fn shared_getter(&self, arg: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, String)> {
        let E::MethodCall(_, receiver, [], _) = arg.kind else {
            return None;
        };
        let ty::Ref(_, inner, hir::Mutability::Not) = *self.check.expr_ty(arg).kind() else {
            return None;
        };
        let ty::Ref(_, outer, hir::Mutability::Not) = *self.check.expr_ty_adjusted(receiver).kind()
        else {
            return None;
        };
        if !outer.has_non_region_param()
            || !outer.ty_adt_def()?.is_struct()
            || !inner.ty_adt_def()?.is_struct()
            || self.program.types.is_partial_view(outer)
            || self.program.types.is_partial_view(inner)
            || !self.local_field_place(receiver)
            || !Self::builtin_read(&self.check, receiver)
            || !Self::builtin_read(&self.check, arg)
        {
            return None;
        }
        let tcx = self.tcx;
        let hir::Node::Expr(parent) = tcx.parent_hir_node(arg.hir_id) else {
            return None;
        };
        let E::MethodCall(_, base, [], _) = parent.kind else {
            return None;
        };
        let observer = self.check.type_dependent_def_id(parent.hir_id)?;
        let result = self.check.expr_ty(parent);
        if base.hir_id != arg.hir_id
            || !observer.is_local()
            || tcx.trait_of_assoc(observer).is_some()
            || !matches!(
                tcx.fn_sig(observer).skip_binder().inputs().skip_binder()[0].kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
            || result.has_non_region_param()
            || result.walk().any(|part| part.as_region().is_some())
            || !self.program.types.is_copy(result)
        {
            return None;
        }
        let id = self.check.type_dependent_def_id(arg.hir_id)?;
        if tcx.trait_of_assoc(id).is_some() || tcx.fn_sig(id).skip_binder().safety().is_unsafe() {
            return None;
        }
        let body = tcx.hir_maybe_body_owned_by(id.as_local()?)?;
        let (binding, tail) = crate::types::views::getter_tail(body)?;
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = tail.kind else {
            return None;
        };
        let E::Field(base, field) = place.kind else {
            return None;
        };
        let check = tcx.typeck_body(body.id());
        if !matches!(base.kind, E::Path(ref path)
                if check.qpath_res(path, base.hir_id) == Res::Local(binding))
            || !Self::builtin_read(check, base)
            || !check.expr_adjustments(place).is_empty()
            || !Self::builtin_read(check, tail)
            || !Self::builtin_read(check, body.value)
        {
            return None;
        }
        Some((receiver, ident(field)))
    }

    // The standard Vec<T> -> &[T] borrow preserves the entire sequence.

    // Structural writeback ordering proof for the rows conversion boundary.
    // The copy representation applies the callee's mutations only when the
    // invocation returns; a trap bypasses the writeback and the host can
    // observe the pre-call state through the blood ABI, while Rust mutates
    // the borrow directly. The conversion is exact only when no mutation of
    // borrowed state anywhere in the callee graph can be followed by a
    // trap-reachable operation. Proven here with bounded transitive
    // expansion; anything unproven is rejected.
    fn rows_ordering_proven(&self, target: DefId, depth: usize) -> bool {
        use rustc_middle::mir::{BinOp, PlaceElem, Rvalue, StatementKind, TerminatorKind};
        if depth == 0 || !self.tcx.is_mir_available(target) {
            return false;
        }
        let body = self.tcx.optimized_mir(target);
        // Borrow-chain tracking: seed with every argument of reference type,
        // then propagate through assignments — a local assigned from a place
        // rooted at a borrowed local (through any projection) or reborrowing
        // it joins the set, to a fixpoint. Locals never touching the chain
        // are owned frame state.
        let mut borrowed_locals: std::collections::HashSet<rustc_middle::mir::Local> =
            std::collections::HashSet::new();
        for (index, decl) in body.local_decls.iter_enumerated().take(body.arg_count + 1).skip(1) {
            if matches!(decl.ty.kind(), ty::Ref(..)) {
                borrowed_locals.insert(index);
            }
        }
        loop {
            let mut grew = false;
            for data in body.basic_blocks.iter() {
                for statement in &data.statements {
                    let StatementKind::Assign(assign) = &statement.kind else {
                        continue;
                    };
                    if borrowed_locals.contains(&assign.0.local) {
                        continue;
                    }
                    let operand_place = match &assign.1 {
                        Rvalue::Use(operand, _) | Rvalue::Cast(_, operand, _) => operand.place(),
                        Rvalue::Ref(_, _, place) => Some(*place),
                        _ => None,
                    };
                    let from_borrowed = operand_place
                        .is_some_and(|place| borrowed_locals.contains(&place.local));
                    if from_borrowed {
                        borrowed_locals.insert(assign.0.local);
                        grew = true;
                    }
                }
            }
            if !grew {
                break;
            }
        }
        let mut mutations = Vec::new();
        let mut traps = Vec::new();
        for (bb, data) in rustc_middle::mir::traversal::reverse_postorder(body) {
            let stmt_mutation = data.statements.iter().any(|statement| {
                let StatementKind::Assign(assign) = &statement.kind else {
                    return false;
                };
                // A write through a dereference of a borrow chain rooted in
                // a function argument reaches state outside the frame:
                // exactly the mutations the writeback reproduces. Writes
                // through owned locals (fresh Boxes, temporaries) never
                // escape and do not count.
                assign.0.projection.iter().any(|elem| matches!(elem, PlaceElem::Deref))
                    && borrowed_locals.contains(&assign.0.local)
            });
            // A call receiving a borrow-chain reference hands the callee
            // the same mutable reach: method mutations like `node.rebalance()`
            // never appear as writes in this frame's MIR, but they commit in
            // memory before any later trap exactly as direct writes do.
            let call_mutation = match &data.terminator().kind {
                TerminatorKind::Call { args: call_args, .. } => call_args.iter().any(|operand| {
                    operand.node.place().is_some_and(|place| {
                        if !borrowed_locals.contains(&place.local) {
                            return false;
                        }
                        // Only a mutable borrow hands the callee write reach;
                        // shared reads (comparators, inspectors) never mutate.
                        let ty = place.ty(&body.local_decls, self.tcx).ty;
                        matches!(ty.kind(), ty::Ref(_, _, rustc_middle::mir::Mutability::Mut))
                    })
                }),
                _ => false,
            };
            if stmt_mutation || call_mutation {
                mutations.push(bb);
            }
            let stmt_trap = data.statements.iter().any(|statement| {
                let StatementKind::Assign(assign) = &statement.kind else {
                    return false;
                };
                matches!(
                    assign.1,
                    Rvalue::BinaryOp(BinOp::Div | BinOp::Rem, _)
                )
            });
            let term_trap = match &data.terminator().kind {
                // Compiler-inserted UB guards for raw-pointer dereferences
                // are unreachable in any UB-free execution — the translated
                // program originates in safe Rust whose pointers carry their
                // alignment — and blood has no raw-pointer model reproducing
                // them. Arithmetic overflow assertions instead are real
                // traps and stay.
                TerminatorKind::Assert { msg, .. } => {
                    // Typed by rustc's assertion kind: only the assertions
                    // reachable in defined behavior count as traps —
                    // arithmetic overflow, division by zero, bounds checks.
                    // Everything else is a compiler-inserted UB guard
                    // (misaligned or null provenance, resume unwinding)
                    // unreachable in any UB-free execution of the safe
                    // source, with no raw-pointer model in blood reproducing
                    // it.
                    use rustc_middle::mir::AssertMessage;
                    matches!(
                        **msg,
                        AssertMessage::BoundsCheck { .. }
                            | AssertMessage::Overflow(..)
                            | AssertMessage::OverflowNeg(..)
                            | AssertMessage::DivisionByZero(..)
                            | AssertMessage::RemainderByZero(..)
                    )
                }
                TerminatorKind::Call { func, .. } => {
                    let func_ty = func.ty(&body.local_decls, self.tcx);
                    match func_ty.kind() {
                        ty::FnDef(id, _) if *id == target => {
                            // Self-recursion is neutral: the property is
                            // coinductive over frames of the same shape —
                            // any trap inside the recursion is covered by
                            // this same per-frame analysis.
                            false
                        }
                        // A call is trap-free only when its own ordering is
                        // proven, transitively. MIR for static dispatch
                        // carries the trait method, not the impl — resolve
                        // through rustc's instance resolution first, so a
                        // concrete local impl like `Side::not` is analyzed
                        // by its body rather than refused as opaque.
                        ty::FnDef(id, fargs) => {
                            let env = ty::TypingEnv::post_analysis(self.tcx, target);
                            let resolved = ty::Instance::try_resolve(self.tcx, env, *id, fargs.skip_binder())
                                .ok()
                                .flatten()
                                .map(|instance| instance.def_id())
                                .unwrap_or(*id);
                            !self.rows_ordering_proven(resolved, depth - 1)
                        }
                        _ => true,
                    }
                }
                _ => false,
            };
            if stmt_trap || term_trap {
                traps.push(bb);
            }
        }
        for &m in &mutations {
            for &t in &traps {
                // Within one block statements precede the terminator, so a
                // same-block trap after a mutation is reachable; across
                // blocks use successor reachability.
                if m == t || self.block_reaches(body, m, t) {
                    return false;
                }
            }
        }
        true
    }

    fn block_reaches(
        &self,
        body: &rustc_middle::mir::Body<'tcx>,
        from: rustc_middle::mir::BasicBlock,
        to: rustc_middle::mir::BasicBlock,
    ) -> bool {
        let mut stack = vec![from];
        let mut visited = std::collections::HashSet::new();
        while let Some(bb) = stack.pop() {
            if bb == to && bb != from {
                return true;
            }
            if !visited.insert(bb) {
                continue;
            }
            for successor in body.basic_blocks[bb].terminator().kind.successors() {
                stack.push(successor);
            }
        }
        false
    }

    // Custom Borrow or Deref could change the view or run arbitrary code.
    fn borrowed_vector(
        &self,
        check: &Checked<'tcx>,
        expr: &'tcx Expr<'tcx>,
    ) -> Option<&'tcx Expr<'tcx>> {
        let E::MethodCall(_, base, [], _) = expr.kind else {
            return None;
        };
        let borrow = check.type_dependent_def_id(expr.hir_id)?;
        let owner = self.tcx.trait_of_assoc(borrow)?;
        let args = check.node_args(expr.hir_id);
        if !self.tcx.is_diagnostic_item(sym::Borrow, owner)
            || !Self::builtin_read(check, expr)
            || !Self::builtin_read(check, base)
            || !matches!(args.type_at(0).kind(), ty::Adt(def, vec_args)
                if self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && matches!(args.type_at(1).kind(), ty::Slice(item) if *item == vec_args.type_at(0)))
        {
            return None;
        }
        Some(base)
    }

    // A concrete argument of an otherwise generic call can select a
    // blanket impl for which we have no Blood witness. Follow a shared
    // observer through rustc's selected methods, keeping the caller's
    // storage as a place. Each body must use its input exactly once and
    // contain only projections and shared calls, including in overrides.
    fn shared_observer(
        &self,
        method: DefId,
        site: ty::GenericArgsRef<'tcx>,
        depth: usize,
    ) -> Option<String> {
        let tcx = self.tcx;
        if depth == 0 || tcx.generics_of(method).count() != site.len() {
            return None;
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let instance = ty::Instance::try_resolve(tcx, env, method, site).ok()??;
        let ty::InstanceKind::Item(id) = instance.def else {
            return None;
        };
        let local = id.as_local()?;
        let body = tcx.hir_maybe_body_owned_by(local)?;
        let (binding, tail) = crate::types::views::getter_tail(body)?;
        let check = Checked {
            raw: tcx.typeck(local),
            tcx,
            args: Some(instance.args),
        };
        if !matches!(check.pat_ty(body.params[0].pat).kind(), ty::Ref(_, _, hir::Mutability::Not))
            || tcx.fn_sig(id).skip_binder().safety().is_unsafe()
        {
            return None;
        }
        if !check.expr_ty(tail).is_usize() && !check.expr_ty(tail).is_bool() {
            return None;
        }
        let E::MethodCall(_, mut receiver, [], _) = tail.kind else {
            return None;
        };
        let target = check.type_dependent_def_id(tail.hir_id)?;
        let suffix = if self.inherent_slice_method(target, &["len", "is_empty"]) {
            receiver = self.borrowed_vector(&check, receiver)?;
            format!(".{}()", tcx.item_name(target))
        } else {
            self.shared_observer(target, check.node_args(tail.hir_id), depth - 1)?
        };
        let mut fields = Vec::new();
        while let E::Field(base, field) = receiver.kind {
            if !Self::builtin_read(&check, receiver)
                || self.program.types.is_partial_view(check.expr_ty_adjusted(base))
                || !check.expr_ty_adjusted(base).ty_adt_def().is_some_and(|def| {
                    def.is_struct() && def.did().is_local()
                })
            {
                return None;
            }
            fields.push(format!(".{}", ident(field)));
            receiver = base;
        }
        if !Self::builtin_read(&check, receiver)
            || !matches!(receiver.kind, E::Path(ref path)
                if check.qpath_res(path, receiver.hir_id) == Res::Local(binding))
        {
            return None;
        }
        fields.reverse();
        fields.push(suffix);
        Some(fields.concat())
    }

    // Prove the selected &U implementation calls the same operation on U
    // once with the original arguments and returns its result unchanged.
    // Track provenance through temporary copies instead of assuming MIR slots.
    fn transparent_reference_impl(
        &self,
        body: &rustc_middle::mir::Body<'tcx>,
        bindings: ty::GenericArgsRef<'tcx>,
        method: DefId,
        expected: ty::GenericArgsRef<'tcx>,
    ) -> Option<()> {
        use rustc_middle::mir::{self, Operand, Rvalue, StatementKind, TerminatorKind};
        let mut sources: HashMap<_, _> = body
            .args_iter()
            .enumerate()
            .map(|(i, local)| (local, (i, false)))
            .collect();
        let source = |operand: &Operand<'tcx>, sources: &HashMap<mir::Local, (usize, bool)>| {
            let (Operand::Copy(place) | Operand::Move(place)) = operand else {
                return None;
            };
            let origin = *sources.get(&place.local)?;
            match (origin, place.projection.as_ref()) {
                (_, []) => Some(origin),
                ((0, false), [mir::ProjectionElem::Deref]) => Some((0, true)),
                _ => None,
            }
        };
        let mut block = mir::START_BLOCK;
        let mut seen = HashSet::new();
        let mut called = false;
        while seen.insert(block) {
            let data = &body.basic_blocks[block];
            for statement in &data.statements {
                match &statement.kind {
                    StatementKind::StorageLive(_)
                    | StatementKind::StorageDead(_)
                    | StatementKind::Nop => {}
                    StatementKind::Assign(assign) => {
                        let (place, Rvalue::Use(input, _)) = &**assign else {
                            return None;
                        };
                        let origin = source(input, &sources)?;
                        sources.insert(place.as_local()?, origin);
                    }
                    _ => return None,
                }
            }
            match &data.terminator().kind {
                TerminatorKind::Goto { target } => block = *target,
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(target),
                    unwind: mir::UnwindAction::Continue,
                    ..
                } if !called && args.len() == body.arg_count => {
                    let ty = func.ty(&body.local_decls, self.tcx);
                    let ty::FnDef(id, params) = *ty.kind() else {
                        return None;
                    };
                    let actual = ty::EarlyBinder::bind(self.tcx, params.skip_binder())
                        .instantiate(self.tcx, bindings)
                        .skip_normalization();
                    if id != method
                        || actual != expected
                        || args
                            .iter()
                            .enumerate()
                            .any(|(i, arg)| source(&arg.node, &sources) != Some((i, i == 0)))
                    {
                        return None;
                    }
                    sources.insert(destination.as_local()?, (body.arg_count, false));
                    called = true;
                    block = *target;
                }
                TerminatorKind::Return
                    if called
                        && sources.get(&mir::RETURN_PLACE) == Some(&(body.arg_count, false)) =>
                {
                    return Some(());
                }
                _ => return None,
            }
        }
        None
    }

    fn unit_data_literal(&self, ty: Ty<'tcx>) -> Option<String> {
        match ty.kind() {
            ty::Tuple(fields) if fields.is_empty() => Some("()".into()),
            ty::Adt(def, args) if def.is_struct() && !def.has_dtor(self.tcx) => {
                if args.has_non_region_param() {
                    return None;
                }
                let fields = def
                    .all_fields()
                    .map(|field| {
                        let value = self.unit_data_literal(
                            field.ty(self.tcx, args).skip_normalization(),
                        )?;
                        let name = field.name.as_str();
                        Some(if name.starts_with(|c: char| c.is_ascii_digit()) {
                            format!("field{name}: {value}")
                        } else {
                            format!("{}: {value}", ident(field.name))
                        })
                    })
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("{} {{ {} }}", self.ty(ty).ok()?, fields.join(", ")))
            }
            _ => None,
        }
    }

    // A shared-slice-to-array conversion copies exactly N scalar elements
    // when the lengths match. The standard conversion cannot be overridden
    // for the foreign array type, and its error payload is zero-sized data.
    // Build the Result in the value world so if-let/match observe the same
    // success or failure as Rust.
    fn array_copy_result(
        &mut self,
        e: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let Some((payload, error)) = result_parts(tcx, self.check.expr_ty(e)) else {
            return Ok(None);
        };
        let ty::Array(elem, len) = payload.kind() else {
            return Ok(None);
        };
        if !(elem.is_numeric() && !wide_int(*elem) || elem.is_bool() || elem.is_char()) {
            return Err("try array conversion element".into());
        }
        let Some(count) = crate::types::array_len(tcx, *len) else {
            return Err("try array conversion length".into());
        };
        if count > 64 {
            return Err("try array conversion length".into());
        }
        let source_ty = self.check.expr_ty(source).peel_refs();
        if !matches!(source_ty.kind(), ty::Slice(inner) | ty::Array(inner, _) if inner == elem) {
            return Err("try array conversion source".into());
        }
        let Some(error_value) = self.unit_data_literal(error) else {
            return Err("try array conversion error".into());
        };
        let source_code = match self.slice_source(source)? {
            Some(source) => source,
            None => self.expr(source)?,
        };
        let suffix = e.hir_id.local_id.as_u32();
        let held = self.unique_local(format!("baTryArray{suffix}"));
        let result_ty = self.ty(self.check.expr_ty(e))?;
        let elements: Vec<String> =
            (0..count).map(|i| format!("{held}[{i}].clone()")).collect();
        self.std_results.insert(e.hir_id);
        Ok(Some(block(&[
            format!("let {held} = {source_code}"),
            format!(
                "if {held}.len() == {count} {{ {result_ty}.Ok([{}]) }} else {{ {result_ty}.Err({error_value}) }}",
                elements.join(", ")
            ),
        ])))
    }

    // `<&mut [T; N] as TryFrom<&mut [T]>>::try_into(...).unwrap()` is an
    // exact-length mutable reborrow, not an elementwise copy. Analysis and
    // rendering are separate so a call can first choose the private callee
    // variant whose corresponding input is a mutable slice view.
    fn mutable_array_conversion(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<MutableArrayConversion<'tcx>>, String> {
        let tcx = self.tcx;
        let E::MethodCall(_, conversion, [], _) = e.kind else {
            return Ok(None);
        };
        let Some(unwrap) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        if tcx.item_name(unwrap).as_str() != "unwrap"
            || unwrap.is_local()
            || tcx.trait_of_assoc(unwrap).is_some()
            || !tcx
                .impl_of_assoc(unwrap)
                .is_some_and(|owner| result_parts(tcx, tcx.type_of(owner).skip_binder()).is_some())
        {
            return Ok(None);
        }
        let Some((payload, _)) = result_parts(tcx, self.check.expr_ty(conversion)) else {
            return Ok(None);
        };
        let ty::Ref(_, array, hir::Mutability::Mut) = payload.kind() else {
            return Ok(None);
        };
        let ty::Array(elem, len) = array.kind() else {
            return Ok(None);
        };
        let Some(count) = crate::types::array_len(tcx, *len) else {
            return Ok(None);
        };
        let E::MethodCall(_, source, [], _) = conversion.kind else {
            return Ok(None);
        };
        let Some(try_into) = self.check.type_dependent_def_id(conversion.hir_id) else {
            return Ok(None);
        };
        if try_into.is_local()
            || !tcx
                .trait_of_assoc(try_into)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryInto, tr))
        {
            return Ok(None);
        }
        let source_ty = self.check.expr_ty_adjusted(source);
        let ty::Ref(_, source_inner, hir::Mutability::Mut) = source_ty.kind() else {
            return Ok(None);
        };
        if !matches!(source_inner.kind(), ty::Slice(inner) if inner == elem) {
            return Ok(None);
        }
        let mut target = source;
        while let E::Use(inner, _) | E::DropTemps(inner) | E::AddrOf(_, _, inner) = target.kind {
            target = inner;
        }
        // `Vec::as_mut_slice` is the exact whole backing slice of the Vec.
        // Keep the owner place rather than treating the temporary slice
        // method result as an independent mutable alias.
        let mut whole_vec = false;
        if let E::MethodCall(_, owner, [], _) = target.kind
            && let Some(method) = self.check.type_dependent_def_id(target.hir_id)
            && self.inherent_vec_method(method, &["as_mut_slice"])
        {
            target = owner;
            whole_vec = true;
        }
        let (base, start, end) = if let E::Index(base, index, _) = target.kind {
            if self.range_full(index) {
                (base, None, None)
            } else {
                let E::Struct(_, fields, hir::StructTailExpr::None) = index.kind else {
                    return Err("mutable array conversion range".into());
                };
                use crate::LangItem::{Range, RangeFrom, RangeTo};
                let Some(range_def) = self.check.expr_ty(index).ty_adt_def() else {
                    return Err("mutable array conversion range".into());
                };
                let ordered: Vec<_> = fields
                    .iter()
                    .map(|field| field.ident.name.as_str())
                    .collect();
                let start;
                let end;
                if self.tcx.is_lang_item(range_def.did(), RangeFrom) && ordered == ["start"] {
                    start = Some(fields[0].expr);
                    end = None;
                } else if self.tcx.is_lang_item(range_def.did(), RangeTo) && ordered == ["end"] {
                    start = None;
                    end = Some(fields[0].expr);
                } else if self.tcx.is_lang_item(range_def.did(), Range)
                    && ordered == ["start", "end"]
                {
                    start = Some(fields[0].expr);
                    end = Some(fields[1].expr);
                } else {
                    return Err("mutable array conversion range".into());
                }
                (base, start, end)
            }
        } else {
            (target, None, None)
        };
        // Only form a mutable cut of a stable local place.
        if !self.local_field_place(base) {
            return Err("mutable array conversion source".into());
        }
        let base_ty = self.check.expr_ty(base).peel_refs();
        if !matches!(base_ty.kind(), ty::Slice(_) | ty::Array(..))
            && !base_ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
        {
            return Err("mutable array conversion source".into());
        }
        Ok(Some(MutableArrayConversion { base, start, end, count, whole_vec }))
    }

    pub(super) fn mutable_array_try_into_view(
        &mut self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<(String, bool)>, String> {
        let Some(view) = self.mutable_array_conversion(e)? else {
            return Ok(None);
        };
        let base = self.expr(view.base)?;
        let count = view.count;
        let start = match view.start {
            Some(start) => self.slice_bound(start)?,
            None => "0u64".into(),
        };
        let end = match view.end {
            Some(end) => self.slice_bound(end)?,
            None => String::new(),
        };
        Ok(Some((
            format!("baTryArrayMut({count}, mut {base}[{start}..{end}])"),
            view.whole_vec,
        )))
    }

    fn array_view_key(
        &self,
        mut key: Key<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        instantiation: Option<ty::GenericArgsRef<'tcx>>,
    ) -> Result<Key<'tcx>, String> {
        for (index, &arg) in args.iter().enumerate() {
            if !matches!(
                self.check.expr_ty_adjusted(arg).kind(),
                ty::Ref(_, array, hir::Mutability::Mut)
                    if matches!(array.kind(), ty::Array(..))
            ) {
                continue;
            }
            if self.byte_buffer_cast_key(arg).is_none()
                && self.array_view_root(arg)?.is_none()
                && !matches!(self.mutable_array_conversion(arg), Ok(Some(_)))
            {
                continue;
            }
            if !key.id.is_local() || index >= 64 {
                return Err("unsupported mutable array view argument".into());
            }
            // A generic &mut T needs the concrete body when T is the
            // entire fixed array. Keep the specialization set finite.
            let mut signature = normalized_signature(self.tcx, key)?;
            let input = signature.inputs().get(index).ok_or("array view parameter")?;
            if key.args.is_none() && matches!(input.peel_refs().kind(), ty::Param(_)) {
                let types = instantiation.ok_or("missing array view substitution")?;
                if types.len() != self.tcx.generics_of(key.id).count()
                    || !types.iter().all(|arg| {
                        arg.as_region().is_some() || arg.as_type().is_some_and(|ty| {
                            matches!(ty.kind(), ty::Array(element, len)
                                if element.is_primitive() && !element.is_str()
                                && crate::types::array_len(self.tcx, *len).is_some_and(|n| n <= 64))
                        })
                    })
                {
                    return Err("unsupported array view substitution".into());
                }
                key.args = Some(self.tcx.erase_and_anonymize_regions(types));
                signature = normalized_signature(self.tcx, key)?;
            }
            if !matches!(signature.inputs().get(index).map(|ty| ty.kind()),
                Some(ty::Ref(_, array, hir::Mutability::Mut)) if matches!(array.kind(), ty::Array(..)))
            {
                return Err("unsupported mutable array view parameter".into());
            }
            key.array_views |= 1u64 << index;
        }
        Ok(key)
    }

    pub(super) fn invoke(
        &mut self,
        key: Key<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        payload: Option<&str>,
    ) -> Code {
        self.invoke_instantiated(key, args, payload, None, None, None)
    }

    // Passing &mut I as the by-value iterator type consumes a snapshot in
    // Blood. It can only stand for the original cursor when this is its sole
    // use, even accounting for closure captures and repeated execution.
    fn final_iterator_borrow(&self, arg: &'tcx Expr<'tcx>, inner: Ty<'tcx>) -> bool {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = arg.kind else {
            return false;
        };
        let Some(local) = self.expr_local(place) else {
            return false;
        };
        let E::Block(block, _) = self.tcx.hir_body_owned_by(self.id.expect_local()).value.kind else {
            return false;
        };
        self.check.expr_ty(place) == inner
            && self.program.types.is_copy(inner)
            && !self.program.types.borrowed(inner)
            && !self.tcx.hir_parent_iter(place.hir_id).any(|(_, node)| {
                matches!(node, hir::Node::Expr(Expr { kind: E::Loop(..) | E::Closure(..), .. }))
            })
            && self.single_local_use(block, local)
    }

    fn iterator_witness_type(
        &self,
        owner: DefId,
        index: u32,
        actual: Ty<'tcx>,
        declared: &[Ty<'tcx>],
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Ty<'tcx>, String> {
        let ty::Ref(_, inner, hir::Mutability::Mut) = *actual.kind() else {
            return Ok(actual);
        };
        let tcx = self.tcx;
        if tcx.lang_items().iterator_trait() != Some(owner) {
            return Ok(actual);
        }
        let (imp, _) = self.program.concrete_local_witness(owner, inner)
            .ok_or("concrete trait witness")?;
        // The forwarding impl on &mut I can select a different default
        // method from I. Restrict erasure to plain next implementations.
        let overrides = tcx.impl_item_implementor_ids(imp);
        if tcx.associated_items(owner).in_definition_order().any(|item| {
            item.is_fn() && item.name().as_str() != "next" && overrides.contains_key(&item.def_id)
        }) {
            return Err("borrowed iterator override".into());
        }
        let mut inputs = declared.iter().enumerate().filter(|(_, input)| {
            input.walk().filter_map(|part| part.as_type()).any(|t| {
                matches!(t.kind(), ty::Param(p) if p.index == index)
            })
        });
        if let Some((position, input)) = inputs.next()
            && matches!(input.kind(), ty::Param(_))
            && inputs.next().is_none()
            && let Some(arg) = args.get(position)
            && self.final_iterator_borrow(arg, inner)
        {
            return Ok(inner);
        }
        Err("borrowed iterator needs writeback".into())
    }

    pub(super) fn invoke_instantiated(
        &mut self,
        key: Key<'tcx>,
        args: &[&'tcx Expr<'tcx>],
        payload: Option<&str>,
        instantiation: Option<ty::GenericArgsRef<'tcx>>,
        bound_args: Option<&[&str]>,
        caller_site: Option<(hir::HirId, rustc_span::Span)>,
    ) -> Code {
        let key = self.array_view_key(key, args, instantiation)?;
        let Some(function) = self.program.functions.get(&key) else {
            if !key.is_original() && self.program.functions.contains_key(&Key::original(key.id)) {
                // A concrete Result may need a different error wrapper, and a
                // conversion call needs the callee's dedicated array-view
                // variant. Resume this body once that signature is available.
                self.request = Some(key);
            }
            return Err(format!("call to {}", self.tcx.def_path_str(key.id)));
        };
        if let Some(load) = &function.thread_load
            && (payload.is_some()
                || bound_args.is_some()
                || !self.program.functions[&self.key]
                    .thread_load
                    .as_ref()
                    .is_some_and(|caller| caller.forwards(load, key.id)))
        {
            return Err("thread-local clone needs a proved owner return".into());
        }
        if function.shared_operation.is_some() {
            if payload.is_some() || bound_args.is_some() {
                return Err("shared operation needs direct arguments".into());
            }
            return self.shared_operation_call(key, args, instantiation)
                .ok_or_else(|| "unresolved shared operation witness".into());
        }
        for &(method, site) in function.shared_methods.keys() {
            let args = instantiation.ok_or("missing shared method arguments")?;
            let actual = self.tcx.try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                ty::EarlyBinder::bind(self.tcx, site).instantiate(self.tcx, args),
            ).map_err(|_| "unresolved shared method arguments")?;
            if !self.program.functions[&self.key].shared_methods.contains_key(&(method, actual)) {
                return Err("missing shared method witness".into());
            }
        }
        let component_site = instantiation.filter(|site| {
            !function.component_ops.is_empty()
                && function.traits.iter().any(|&(_, index)| matches!(site.type_at(index as usize).kind(), ty::Adt(..)))
        });
        if function.reference_field.is_some()
            && (key.args.is_none() || !matches!(args, [owner]
                if self.program.functions[&self.key].reference_receivers.contains(&owner.hir_id)))
        {
            return Err("unproven reference field".into());
        }
        // Only the exact HIR return site may use a narrowed enum ABI.
        // Conversions and generic witnesses are still checked below.
        if function.variant_output.is_some() {
            let caller = &self.program.functions[&self.key];
            if caller.output != function.output
                || !caller_site.is_some_and(|(site, _)| caller.variant_output.as_ref()
                    .is_some_and(|proof| proof.forwards(site, key.id)))
            {
                return Err("unproved output-only variant call".into());
            }
        } else if function.output_constructor.is_some() {
            return Err("output-only enum variant".into());
        }
        if function.state_input || function.state_output {
            self.check_state_forward(function, args)?;
        }
        if (function.entry_fold.is_some() || function.group_fold.is_some())
            && key.args.is_none() && self.tcx.generics_of(key.id).count() > 0 {
            return Err("entry fold requires a verified instance".into());
        }
        if key.args.is_some()
            && let Some(original) = self.program.functions.get(&Key::original(key.id))
        {
            if original.group_fold.is_some() && function.group_fold.is_none() {
                return Err("unsupported group fold substitution".into());
            }
            if original.entry_fold.is_some() && function.entry_fold.is_none() {
                return Err("unsupported entry fold substitution".into());
            }
        }
        if function.any_type_id.is_some() {
            return Err("Any projection requires a borrowed host handle".into());
        }
        if function.static_object.is_some() {
            return Err("static object requires host dispatch".into());
        }
        if function.cell_setter.is_some() {
            return Err("RefCell setter requires an exclusive host borrow".into());
        }
        let forwarded_object = if !function.mutable_virtual_calls.is_empty()
            && function.virtual_calls.is_empty()
            && function.getter_transforms.is_empty()
            && function.generics.len() == 1
            && payload.is_none() && bound_args.is_none()
            && self.key.is_original()
            && let Some(arg) = args.last()
            && let Some((owner, param, place)) = crate::program::mutable_object_argument(&self.check, arg)
            && !matches!(place.kind, E::Field(base, _) if self.program.types.is_partial_view(self.check.expr_ty(base)))
            && function.mutable_virtual_calls.values().all(|&tr| tr == owner)
            && self.program.functions[&self.key].traits.contains(&(owner, param.index))
            && match args {
                [_] => true,
                [receiver, _] => {
                    // The shared receiver is already a complete Blood value.
                    // Reject a transformed getter, a partial view or a deref.
                    let ty = self.check.expr_ty(receiver);
                    self.expr_local(receiver).is_some()
                        && crate::program::builtin_reborrow(self.check.expr_adjustments(receiver))
                        && matches!(ty.kind(), ty::Adt(def, _) if def.is_struct() && def.did().is_local())
                        && self.program.types.slice_snapshot_element(ty)
                        && !self.program.types.is_partial_view(ty)
                        && matches!(self.check.expr_ty_adjusted(receiver).kind(),
                            ty::Ref(_, inner, hir::Mutability::Not) if *inner == ty)
                        && function.params.len() == 2
                        && function.params[0].1 == self.ty(ty)?
                }
                _ => false,
            }
        {
            Some((args.len() - 1, place))
        } else {
            None
        };
        if let Some(write) = &function.shared_write {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].shared_write.as_ref()
                    .is_some_and(|caller| caller.forwards(write, key.id, args))
            {
                return Err("unproved shared cell assignment".into());
            }
        } else if let Some(projection) = &function.rc_projection {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].rc_projection.as_ref()
                    .is_some_and(|caller| caller.forwards(projection, key.id, args))
            {
                return Err("unproved Rc identity projection".into());
            }
        } else if let Some(builder) = &function.callback_builder {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].callback_builder.as_ref()
                    .is_some_and(|caller| caller.forwards(builder, key.id, args))
            {
                return Err("unproved callback builder reborrow".into());
            }
        } else if let Some(dispatch) = &function.field_dispatch {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].field_dispatch.as_ref()
                    .is_some_and(|caller| caller.forwards(dispatch, key.id, args))
            {
                return Err("unproved trait field reborrow".into());
            }
        } else if let Some(take) = &function.field_take {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].field_take.as_ref()
                    .is_some_and(|caller| caller.forwards(take, key.id, args))
            {
                return Err("unproved mutable field transfer".into());
            }
        } else if let Some(read) = &function.shared_read {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].shared_read.as_ref()
                    .is_some_and(|caller| caller.forwards(read, key.id, args))
            {
                return Err("unproved shared cell receiver".into());
            }
        } else if let Some(constructor) = &function.dynamic_output {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].dynamic_output.as_ref()
                    .is_some_and(|caller| caller.forwards(constructor, key.id, args))
            {
                return Err("unproved dynamic constructor transfer".into());
            }
        } else if let Some(field) = &function.dynamic_field {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].dynamic_field.as_ref()
                    .is_some_and(|caller| caller.forwards(field, key.id, args))
            {
                return Err("unproved dynamic field projection".into());
            }
        } else if let Some(dispatch) = &function.hook_dispatch {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].hook_dispatch.as_ref()
                    .is_some_and(|caller| caller.forwards(dispatch, key.id, args))
            {
                return Err("unproved hook receiver or context".into());
            }
        } else if let Some(dispatch) = &function.box_dispatch {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].box_dispatch.as_ref()
                    .is_some_and(|caller| caller.forwards(dispatch, key.id, args))
            {
                return Err("unproved optional box receiver".into());
            }
        } else if let Some(read) = &function.indexed_read {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].indexed_read.as_ref()
                    .is_some_and(|caller| caller.forwards(read, key.id, args))
            {
                return Err("unproved indexed read receiver".into());
            }
        } else if let Some(slots) = &function.rc_slots {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].rc_slots.as_ref()
                    .is_some_and(|caller| caller.forwards(slots, key.id, args))
            {
                return Err("unproved shared record receiver".into());
            }
        } else if let Some(operation) = &function.rc_dispatch {
            if bound_args.is_some() || payload.is_some()
                || !self.program.functions[&self.key].rc_dispatch.as_ref()
                    .is_some_and(|caller| caller.forwards(operation, key.id, args))
            {
                return Err("unproved mutable Rc dispatch receiver".into());
            }
        } else if function.erased_borrows && forwarded_object.is_none() && !(
            matches!(args, [receiver] if self.program.functions[&self.key].forwarded_getter
                == Some((key.id, receiver.hir_id)))
            && !function.getter_transforms.is_empty()
            && function.params[0].1 == self.program.functions[&self.key].params[0].1
        ) {
            return Err("unrepresented borrowed call argument".into());
        }
        if function.copied_callback.is_some() {
            return Err("unresolved callback default witness".into());
        }
        if let Some(mode) = function.chain_view {
            let [owner] = args else { return Err("chain view owner".into()) };
            let actual = self.check.expr_ty(owner).peel_refs();
            if self.program.types.chain_view_element(actual).is_none() {
                return Err("observable chain payload".into());
            }
            if mode == hir::Mutability::Not
                && self.program.functions[&self.key].chain_view != function.chain_view
            {
                return Err("shared chain view requires a forwarding caller".into());
            }
        }
        // The caller must write the borrowed value back; only the loan paths do.
        if function.loan_projection.is_some() && !std::mem::take(&mut self.loan_claimed) {
            return Err("mutable loan use".into());
        }
        // Shared Rust references can observe writes through Cell. Blood
        // passes the read-only argument by value. Reject common roots,
        // including projections, after propagating the callee's effects.
        let shared = |arg| {
            matches!(
                self.check.expr_ty_adjusted(arg).kind(),
                ty::Ref(_, _, hir::Mutability::Not)
            )
        };
        for &index in &function.effects.mutable {
            if let Some(&arg) = args.get(index)
                && shared(arg)
                && let Some(root) = self.place_root(arg)
                && args.iter().enumerate().any(|(i, other)| {
                    i != index && shared(other) && self.place_root(other) == Some(root)
                })
            {
                return Err("aliased mutable argument".into());
            }
        }
        for index in function.callables.values().filter_map(|cb| cb.snapshot_param) {
            let data = instantiation
                .and_then(|args| args.get(index as usize))
                .and_then(|arg| arg.as_type())
                .ok_or("unresolved callback snapshot")?;
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if data.has_non_region_param() || self.program.types.borrowed(data)
                || !data.is_freeze(self.tcx, env)
                || !self.program.types.snapshot_cloneable_data(data)
            {
                return Err("unsupported callback snapshot".into());
            }
        }
        // Only the parameters marked Copy in the generated signature need
        // copyable substitutions. In particular, Self::Item: Copy says
        // nothing about Self. Use rustc's indices, which include lifetimes.
        let caller = &self.program.functions[&self.key];
        let copy_argument = |actual: Ty<'tcx>| {
            matches!(actual.kind(), ty::Param(param) if caller.copies.contains(&param.index))
                || (caller.legacy_copy && actual.has_non_region_param())
                || self.program.types.is_copy(actual)
        };
        if key.args.is_none()
            && let Some(args) = instantiation
        {
            for &index in &function.copies {
                let actual = args
                    .get(index as usize)
                    .and_then(|arg| arg.as_type())
                    .ok_or("unresolved copy argument")?;
                if !copy_argument(actual) {
                    return Err("generic argument that moves".into());
                }
            }
        }
        // Generated type parameters are Copy unless the driver could prove a
        // move is enough, so a concrete type that moves cannot be passed.
        let declared = self.tcx.fn_sig(key.id).skip_binder().inputs().skip_binder();
        for (input, &arg) in declared.iter().zip(args) {
            let input = input.peel_refs();
            let whole_actual = self.check.expr_ty_adjusted(arg).peel_refs();
            let mut seen = Vec::new();
            for param in input
                .walk()
                .filter_map(|part| part.as_type())
                .filter_map(|ty| match ty.kind() {
                    ty::Param(param) => Some(param),
                    _ => None,
                })
            {
                if seen.contains(&param.index) {
                    continue;
                }
                seen.push(param.index);
                let name = if param.name == rustc_span::kw::SelfUpper {
                    "BaSelf".to_owned()
                } else {
                    type_param_name(param.name, param.index)
                };
                // A projection such as &[P::Item] need not contain P after
                // normalization. In that case use rustc's substitution for P.
                let actual = param_substitution(input, whole_actual, param.index)
                    .or_else(|| instantiation?.get(param.index as usize)?.as_type())
                    .unwrap_or(whole_actual);
                if key.args.is_none()
                    && function
                        .generics
                        .iter()
                        .any(|generic| generic.starts_with(&format!("{name}: Copy")))
                    && !copy_argument(actual)
                {
                    return Err("generic argument that moves".into());
                }
            }
        }
        // External trait bounds need a witness for the concrete argument.
        let mut borrowed_text = Vec::new();
        if let Some(index) = function.imported_into_string {
            let owner = self.tcx.get_diagnostic_item(sym::Into).ok_or("Into trait")?;
            let actual = instantiation
                .and_then(|args| args.get(index as usize))
                .and_then(|arg| arg.as_type())
                .ok_or("missing Into<String> substitution")?;
            if !self.into_string_bound(key.id, owner, index) {
                return Err("unproven Into<String> bound".into());
            }
            self.string_substitution(actual, declared, index, &mut borrowed_text)?;
        }
        // A specialized call can bypass the witness internally while the
        // corresponding public generic remains callable with the same
        // concrete arguments. Register the exact standard Deref impl for
        // that instantiation as part of normal witness propagation.
        if key.args.is_some()
            && let Some(instantiation) = instantiation
            && let Some(original) = self.program.functions.get(&Key::original(key.id))
        {
            for &(owner, index) in &original.traits {
                let Some(actual) = instantiation
                    .get(index as usize)
                    .and_then(|arg| arg.as_type())
                else {
                    continue;
                };
                if !actual.has_non_region_param()
                    && self.tcx.lang_items().deref_trait() == Some(owner)
                {
                    self.register_std_deref_impl(owner, actual);
                }
                if self.tcx.is_diagnostic_item(sym::BorrowMut, owner)
                    && let ty::Adt(def, args) = actual.kind()
                    && self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && self.borrows_slice(owner, key.id, instantiation, index, args.type_at(0))
                {
                    self.concrete_witnesses.push((owner, actual));
                }
            }
        }
        if key.args.is_none()
            && let Some(instantiation) = instantiation
        {
            for &(owner, index) in &function.traits {
                let Some(actual) = instantiation
                    .get(index as usize)
                    .and_then(|arg| arg.as_type())
                else {
                    continue;
                };
                let concrete_external = !actual.has_non_region_param() && !actual.is_primitive();
                let local = actual
                    .peel_refs()
                    .ty_adt_def()
                    .is_some_and(|def| def.did().is_local());
                if owner.is_local() && !actual.has_non_region_param() {
                    // A blanket impl for a dependency type has no concrete
                    // witness. Specialize a proven shared read at this site.
                    if concrete_external
                        && !local
                        && self.program.concrete_local_witness(owner, actual).is_none()
                    {
                        if let [receiver] = args
                            && payload.is_none()
                            && bound_args.is_none()
                            && Self::builtin_read(&self.check, receiver)
                            && matches!(self.check.expr_ty_adjusted(receiver).kind(),
                                ty::Ref(_, _, hir::Mutability::Not))
                            && self.local_field_place(receiver)
                            && let Some(suffix) = self.shared_observer(key.id, instantiation, 8)
                        {
                            return Ok(format!("{}{suffix}", self.expr(receiver)?));
                        }
                        return Err("local trait witness".into());
                    }
                    self.concrete_witnesses.push((owner, actual));
                }
                if self.tcx.is_diagnostic_item(sym::IntoIterator, owner)
                    && !actual.has_non_region_param()
                    && function.operations.iter().any(|operation| {
                        operation.owner == owner && operation.name == "into_iter_next"
                    })
                {
                    self.concrete_witnesses.push((owner, actual));
                }
                if self.tcx.lang_items().iterator_trait() == Some(owner)
                    && function.operations.iter().any(|operation| {
                        operation.owner == owner
                            && matches!(
                                self.tcx.item_name(operation.method).as_str(),
                                "all" | "any" | "find" | "find_map"
                            )
                    })
                {
                    let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                    if super::traits::iterator_try_fold_overridden(
                        self.tcx, env, owner, actual,
                    ) {
                        return Err("iterator try_fold witness".into());
                    }
                }
                if !concrete_external {
                    continue;
                }
                // Erasing &T to T cannot prove a forwarding AsRef impl.
                // Check the selected implementor against every live view.
                if local && self.tcx.is_diagnostic_item(sym::AsRef, owner) {
                    self.concrete_witnesses.push((owner, actual));
                }
                // Declared iterator bounds need the same complete witness
                // as bounds discovered during projection propagation. A
                // separate user of the trait may need an unavailable method.
                if local
                    && (self.tcx.lang_items().iterator_trait() == Some(owner)
                        || self.double_ended_trait() == Some(owner))
                {
                    let witness = self.iterator_witness_type(owner, index, actual, declared, args)?;
                    self.concrete_witnesses.push((owner, witness));
                }
                if !owner.is_local() && (!local || self.tcx.is_lang_item(owner, LangItem::Clone)) {
                    if (self.tcx.is_diagnostic_item(sym::Borrow, owner)
                        || self.tcx.is_diagnostic_item(sym::BorrowMut, owner))
                        && let ty::Adt(def, vec_args) = actual.kind()
                        && self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    {
                        if !self.borrows_slice(owner, key.id, instantiation, index, vec_args.type_at(0)) {
                            return Err("unsupported Vec borrow target".into());
                        }
                        self.concrete_witnesses.push((owner, actual));
                        continue;
                    }
                    // Both String and &str map to Blood str. Only accept the
                    // exact standard target: a different Into destination may
                    // select a user conversion even on the same source type.
                    if self.tcx.is_diagnostic_item(sym::Into, owner)
                        && self.into_string_bound(key.id, owner, index)
                    {
                        self.string_substitution(actual, declared, index, &mut borrowed_text)?;
                        self.program.into_string.set(true);
                        continue;
                    }
                    // Vec<T>, [T; N] and [T] implement Deref with the exact
                    // standard semantics, so the impl can be synthesized for
                    // the concrete type instead of rejecting the body.
                    if self.tcx.lang_items().deref_trait() == Some(owner)
                        && self.register_std_deref_impl(owner, actual)
                    {
                        continue;
                    }
                    if self.register_std_to_string_impl(owner, actual) {
                        continue;
                    }
                    if self.register_std_range_iterator_impl(owner, actual, &function.operations)? {
                        self.concrete_witnesses.push((owner, actual));
                        continue;
                    }
                    if self.tcx.is_lang_item(owner, LangItem::Clone) && local
                        && self.program.concrete_local_witness(owner, actual).is_some()
                    {
                        self.concrete_witnesses.push((owner, actual));
                        continue;
                    }
                    // Resolving a dependency impl proves Rust dispatch only.
                    // Require the emitted Blood witness to cover the live
                    // operations as well, just as for a local implementor.
                    // External enum implementors (Cow and similar) erase to
                    // representations whose inner standard witnesses Blood
                    // cannot provide, so their emitted bodies would not pass
                    // the checker: keep them TODO conservatively.
                    let actual_is_external_enum = matches!(
                        actual.peel_refs().kind(),
                        ty::Adt(def, _) if def.is_enum() && !def.did().is_local()
                    );
                    if !owner.is_local()
                        && !actual_is_external_enum
                        && let Some(imp) = self.resolve_cross_impl(owner, actual)
                    {
                        let mut impls = self.program.cross_impls.borrow_mut();
                        let key = (owner, imp, format!("{actual}"));
                        if !impls.contains(&key) {
                            impls.push(key);
                        }
                        self.concrete_witnesses.push((owner, actual));
                        continue;
                    }
                    return Err("standard trait witness".into());
                }
            }
        }
        // A trait method instantiated back on its own concrete implementor
        // needs the complete witness inside the impl itself. Blood traits are
        // all-or-nothing, so reject this recursive concrete instantiation
        // instead of emitting a package that names a missing impl.
        if let Some(instantiation) = instantiation
            && let Some(imp) = self.tcx.impl_of_assoc(self.id)
            && self
                .tcx
                .impl_item_implementor_ids(imp)
                .items()
                .any(|(_, &implemented)| implemented == self.id)
        {
            let imp_trait = self
                .tcx
                .impl_trait_ref(imp)
                .instantiate_identity()
                .skip_normalization()
                .def_id;
            let imp_ty = self
                .tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization();
            let generics = self.tcx.generics_of(key.id);
            for &(owner, index) in &function.traits {
                if owner != imp_trait || owner.is_local() {
                    continue;
                }
                let actual = generics
                    .own_params
                    .iter()
                    .find(|param| param.index == index)
                    .and_then(|param| instantiation.get(param.index as usize))
                    .and_then(|arg| arg.as_type());
                if actual.is_some_and(|actual| {
                    !actual.has_non_region_param()
                        && self.tcx.erase_and_anonymize_regions(actual)
                            == self.tcx.erase_and_anonymize_regions(imp_ty)
                }) {
                    return Err("recursive concrete trait witness".into());
                }
            }
        }
        if self.overwritten_argument(args) {
            return Err("argument changed by a later argument".into());
        }
        let streams = (!function.streams.is_empty() || !function.readers.is_empty())
            .then(|| self.tcx.fn_sig(key.id).skip_binder().inputs().skip_binder());
        // shared_as_ref_view rewrites a helper to the transparent target
        // view. Cow is the one supported implementor whose representation is
        // not already that view, so passing it across the rewritten boundary
        // performs exactly the read that Cow::as_ref performs in Rust.
        let cow_as_ref_read = key
            .args
            .filter(|key_args| {
                instantiation.is_some_and(|instantiation| {
                    crate::types::shared_as_ref_view(self.tcx, key.id, instantiation)
                        .is_some_and(|view| view == *key_args)
                })
            })
            .and_then(|key_args| {
                let original = instantiation?.types().next()?;
                let view = key_args.types().next()?.peel_refs();
                let mut source = original;
                while let ty::Ref(_, inner, hir::Mutability::Not) = source.kind() {
                    source = *inner;
                }
                if view.is_str() && crate::types::cow_str(self.tcx, source) {
                    Some("baCowStrRead")
                } else if matches!(
                    view.kind(),
                    ty::Slice(element)
                        if matches!(element.kind(), ty::Uint(ty::UintTy::U8))
                ) && crate::types::cow_byte_slice(self.tcx, source)
                {
                    Some("baCowBytesRead")
                } else {
                    None
                }
            });
        let mut setup = Vec::new();
        let mut values = Vec::new();
        let mut uninit_writebacks = Vec::new();
        let mut rows_writebacks: Vec<(String, String, String)> = Vec::new();
        let mut branch_writebacks: Vec<(String, String)> = Vec::new();
        let mut read_name = None;
        for (index, &arg) in args.iter().enumerate() {
            if index == 1 && function.shared_write.as_ref().is_some_and(|write| write.linear()) {
                values.push(format!("move {}", self.program.functions[&self.key].params[1].0));
                continue;
            }
            if index == 0 && function.dynamic_output.as_ref().is_some_and(|output| output.linear()) {
                values.push(format!("move {}", self.program.functions[&self.key].params[0].0));
                continue;
            }
            if let Some(owner) = &function.thread_owner
                && owner.index == index
            {
                let caller = &self.program.functions[&self.key];
                let source = caller.thread_owner.as_ref()
                    .filter(|input| input.forwards(owner, arg.hir_id))
                    .ok_or("unproven thread-local owner transfer")?;
                if bound_args.is_some() || payload.is_some() {
                    return Err("indirect thread-local owner transfer".into());
                }
                values.push(format!("move {}", caller.params[source.index].0));
                continue;
            }
            if let Some((position, place)) = forwarded_object && position == index {
                values.push(format!("mut {}", self.direct_value(place)?));
                continue;
            }
            if function.byte_cursor_input == Some(index) {
                if let Some(source) = self.byte_raw_pointer_source(arg, hir::Mutability::Mut) {
                    if payload.is_some() || bound_args.is_some() {
                        return Err("indirect byte writer argument".into());
                    }
                    values.push(format!("mut ({})[..]", self.expr(source)?));
                    values.push("0i64".into());
                    continue;
                }
                let Some((buffer, cursor)) = self.byte_cursor_code(arg)? else {
                    return Err("unproven byte writer argument".into());
                };
                values.push(format!("mut {buffer}"));
                values.push(cursor);
                continue;
            }
            if key.args.is_none()
                && self
                    .program
                    .types
                    .unsafe_outparams
                    .get(&key.id)
                    .is_some_and(|indexes| indexes.contains(&index))
            {
                let Some(local) = crate::program::unsafe_outparams::uninit_as_mut_ptr_local(
                    self.tcx,
                    self.check.raw,
                    arg,
                ) else {
                    return Err("unproven raw out-parameter argument".into());
                };
                let place = self
                    .bindings
                    .get(&local)
                    .cloned()
                    .unwrap_or_else(|| self.local_name(local));
                let ty::RawPtr(pointee, hir::Mutability::Mut) = *declared[index].kind() else {
                    return Err("proved raw out-parameter pointee".into());
                };
                let blood = self.ty(pointee)?;
                let default = scalar_default(pointee).ok_or("proved raw out-parameter scalar")?;
                let temporary = self.unique_local(format!(
                    "baOut{}x{}",
                    arg.hir_id.local_id.as_u32(),
                    index
                ));
                // The MaybeUninit itself stays an explicit Option. This scalar
                // temporary is only the write slot for a callee proved to
                // overwrite it unconditionally before a normal return; after
                // that writeback the local becomes initialized.
                setup.push(format!("let {temporary}: {blood} = {default}"));
                uninit_writebacks.push((place, blood, temporary.clone()));
                values.push(format!("mut {temporary}"));
                continue;
            }
            // IndexedRead::forwards has verified this exact argument and
            // callee. The provider needs the wrapper, not just its Rc id.
            if index == 0 && function.indexed_read.is_some() {
                values.push(self.program.functions[&self.key].params[0].0.clone());
                continue;
            }
            // RcProjection::forwards checked the exact fields and argument order.
            if function.rc_projection.as_ref().is_some_and(|p| index < p.arity()) {
                values.push(self.program.functions[&self.key].params[index].0.clone());
                continue;
            }
            // The same Rust input may lower to a snapshot or an identity.
            // Forward only the original token to its exact local parameter.
            let token = function
                .params
                .get(index)
                .is_some_and(|(_, ty)| ty == crate::types::views::RC_IDENTITY);
            if token
                || declared
                    .get(index)
                    .is_some_and(|ty| self.program.types.rc_identity_input(*ty))
            {
                if !token
                    || bound_args.is_some()
                    || payload.is_some()
                    || function.effects.mutable.contains(&index)
                    || function.owned.contains(&index)
                {
                    return Err("incompatible shared Rc input".into());
                }
                let (_, _, binding) = self
                    .program
                    .types
                    .rc_identity_forward(self.check.raw, arg)
                    .filter(|&(id, position, _)| id == key.id && position == index)
                    .ok_or("call requires an Rc allocation identity")?;
                values.push(self.rc_identity_token(binding)?.to_owned());
                continue;
            }
            if let Some(inputs) = streams
                && let ty::Param(param) = inputs[index].kind()
                && function.readers.contains(&param.index)
            {
                if !self.reader(self.check.expr_ty(arg)) {
                    return Err("reader argument".into());
                }
                values.push(self.expr(arg)?);
                continue;
            }
            if let Some(inputs) = streams
                && let ty::Param(param) = inputs[index].kind()
                && let Some(&item) = function.streams.get(&param.index)
            {
                values.push(self.stream_argument(arg, key.id, index, item)?);
                continue;
            }
            let fn_pointer_param = matches!(
                declared.get(index).map(|ty| ty.peel_refs().kind()),
                Some(ty::FnPtr(..))
            );
            let callable_param = match declared.get(index).map(|ty| ty.peel_refs().kind()) {
                Some(ty::Param(param)) if function.callables.contains_key(&param.index) => {
                    Some(param.index)
                }
                _ => None,
            };
            let callable = callable_param.is_some()
                || (fn_pointer_param && {
                    // Blood closures are second-class: a closure literal typed
                    // by an outer generic parameter is refused outright.
                    let mut value = arg;
                    while let E::Use(inner, _) | E::DropTemps(inner) = value.kind {
                        value = inner;
                    }
                    if let E::Closure(closure) = value.kind {
                        let body = self.tcx.hir_body(closure.body);
                        body.params
                            .iter()
                            .all(|param| !self.check.pat_ty(param.pat).has_non_region_param())
                    } else {
                        true
                    }
                });
            if index == 1 && function.format_object.is_some() {
                if bound_args.is_some() {
                    return Err("bound format object".into());
                }
                let caller = &self.program.functions[&self.key];
                let Some(crate::program::FormatObject::Forward(key)) = caller.format_object else {
                    values.push(self.format_object_argument(arg)?);
                    continue;
                };
                if self.expr_local(arg) != Some(key)
                    || !crate::program::object_reborrow(self.check.expr_adjustments(arg))
                    || self.tcx.erase_and_anonymize_regions(self.check.expr_ty(arg))
                        != self.tcx.erase_and_anonymize_regions(self.check.expr_ty_adjusted(arg))
                {
                    return Err("format object adjustment".into());
                }
                self.forwarded_format_args.insert(arg.hir_id);
                values.push(caller.params[1].0.clone());
                continue;
            }
            let mut value = if let Some(&binding) = bound_args.and_then(|args| args.get(index)) {
                binding.to_owned()
            } else if index == 0
                && let Some(binding) = payload
            {
                binding.to_owned()
            } else if callable {
                let moves = callable_param.and_then(|param| {
                    function
                        .callables
                        .get(&param)
                        .map(|callable| match component_site {
                            Some(_) => vec![true],
                            None => callable.moves.clone(),
                        })
                });
                // A by-value F instantiated with &mut G forwards the caller's
                // callback via the blanket FnMut implementation. Only forward
                // a direct parameter reborrow with matching Blood move modes.
                let borrowed = matches!(declared[index].kind(),
                    ty::Ref(_, inner, hir::Mutability::Mut) if matches!(inner.kind(), ty::Param(_)));
                let slice_snapshot = callable_param
                    .and_then(|param| function.callables.get(&param))
                    .and_then(|cb| cb.snapshot_param)
                    .and_then(|param| instantiation?.get(param as usize)?.as_type())
                    .is_some_and(|ty| matches!(ty.kind(), ty::Slice(_)));
                if slice_snapshot {
                    self.callback_value(arg, moves.as_deref(), true)?
                } else if let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, local) = arg.kind
                    && self.check.expr_ty_adjusted(arg) == self.check.expr_ty(arg)
                    && let E::Path(ref path) = local.kind
                    && let Res::Local(binding) = self.check.qpath_res(path, local.hir_id)
                    && (borrowed || (matches!(declared[index].kind(), ty::Param(_))
                        && self.tcx.hir_body_owned_by(self.id.expect_local()).params.iter().any(
                            |p| matches!(p.pat.kind, hir::PatKind::Binding(_, id, _, _) if id == binding)
                        )))
                    && let ty::Param(param) = self.check.expr_ty(local).kind()
                    && let Some(callback) = self.program.functions[&self.key]
                        .callables
                        .get(&param.index)
                    && moves.as_ref() == Some(&callback.moves)
                {
                    self.function_value(local, moves.as_deref())?
                } else {
                    self.function_value(arg, moves.as_deref())?
                }
            } else if let Some(slice) = self.exact_chunk_argument(arg) {
                slice
            } else if key.array_view(index) && self.byte_buffer_cast_key(arg).is_some() {
                self.byte_buffer_cast_arg(arg)?
            } else if function.effects.mutable.contains(&index)
                && let Some((tree, item)) = declared
                    .get(index)
                    .and_then(|ty| self.program.types.branch_rows_mut(*ty))
                && !self.rows_represented_place(arg)
            {
                // The callee parameter is representationally packed rows, but
                // this place stores the materialized Option<Box>: the mutable
                // borrow converts across the boundary. Extraction is exact
                // because rows empty is None and packing a none is empty rows;
                // the restore opens the rows back into the same option shape.
                let place_expr = if let E::AddrOf(_, _, inner) = arg.kind {
                    inner
                } else {
                    arg
                };
                // A conditional branch projection `receiver.child_mut(sel)`
                // passed as the rows argument: the selected child field IS
                // rows in the node representation, so the borrow converts
                // through a scoped extraction — replace the selected field's
                // rows before the call, pass them as the rows parameter, and
                // restore them into the same field after. The selector is
                // materialized once so extraction and restore agree, and the
                // two fields are distinct by the projection proof.
                if let Some((proj_receiver, selector, pairs)) = self.branch_choice_projection(place_expr) {
                    if !self.inert_place(proj_receiver) || !self.inert_place(selector) {
                        return Err("branch projection argument with effects".into());
                    }
                    // The callee failing would propagate past the writeback
                    // with the place emptied; argument exits are ordered
                    // before the extraction by materialization instead. A
                    // trap inside the callee is equally exposed through the
                    // blood ABI, so the conversion requires a callee proven
                    // free of user-code dispatch, division, indexing and
                    // other trapping constructs.
                    if !function.effects.fails.is_empty() {
                        return Err("branch rows boundary across unproven exit".into());
                    }
                    if !self.rows_ordering_proven(key.id, 8) {
                        return Err("branch rows boundary mutation before trap".into());
                    }
                    if values.len() != index {
                        // Argument representations can expand or collapse
                        // (wide pairs, forwarded objects): positional
                        // indexing is only exact when one value per
                        // position exists up to the conversion point.
                        return Err("branch rows boundary argument positions".into());
                    }
                    self.order_boundary_arguments(args, &mut values, &mut setup, index)?;
                    let serial = arg.hir_id.local_id.as_u32();
                    let sel_name = self.unique_local(format!("baProjSel{serial}"));
                    let rows_name = self.unique_local(format!("baProjRows{serial}"));
                    let sel_text = self.expr(selector)?;
                    let base = self.branch_receiver(proj_receiver)?;
                    let mut extract_arms = Vec::new();
                    let mut restore_arms = Vec::new();
                    for (variant, field) in pairs.iter() {
                        extract_arms.push(format!(
                            ".{variant} => ({base}).{field}.clone()",
                            variant = variant,
                            field = ident(field),
                        ));
                        restore_arms.push(format!(
                            ".{variant} => {{ ({base}).{field} = {rows_name} }}",
                            variant = variant,
                            field = ident(field),
                        ));
                    }
                    if extract_arms.len() != 2 {
                        return Err("branch choice arity".into());
                    }
                    setup.push(format!("let {sel_name} = {sel_text}"));
                    setup.push(format!(
                        "let {rows_name} = match {sel_name} {{ {}, {} }}",
                        extract_arms[0], extract_arms[1],
                    ));
                    branch_writebacks.push((
                        sel_name.clone(),
                        format!("match {sel_name} {{ {}, {} }}", restore_arms[0], restore_arms[1]),
                    ));
                    values.push(format!("mut {rows_name}"));
                    continue;
                }
                // The place is evaluated once for extraction and once for the
                // restore, so it must be observationally pure: inert places
                // only, and the conversion is rejected when anything between
                // the extraction and the restore can leave the block early
                // with the place still emptied.
                if !self.inert_place(place_expr) {
                    return Err("branch rows boundary place with effects".into());
                }
                if values.len() != index {
                        // Argument representations can expand or collapse
                        // (wide pairs, forwarded objects): positional
                        // indexing is only exact when one value per
                        // position exists up to the conversion point.
                        return Err("branch rows boundary argument positions".into());
                    }
                    self.order_boundary_arguments(args, &mut values, &mut setup, index)?;
                // The extraction setup is emitted before every argument of
                // the invocation, so an exit through `?` in ANY other
                // argument — not only the later ones — would leave the place
                // emptied while the caller still observes it.
                // The callee failing would propagate past the writeback
                // with the place emptied; argument exits are ordered before
                // the extraction by materialization instead. Traps inside
                // the callee are equally exposed through the blood ABI.
                if !function.effects.fails.is_empty() {
                    return Err("branch rows boundary across unproven exit".into());
                }
                if !self.rows_ordering_proven(key.id, 8) {
                    return Err("branch rows boundary mutation before trap".into());
                }

                // The place text is emitted twice — at the extraction and
                // again in the writeback — so it must be inert: an indexing
                // place would evaluate the index twice against state the
                // callee may have changed, and any effect would duplicate.
                if !self.inert_place(place_expr) {
                    return Err("branch rows boundary place with effects".into());
                }
                let place_probe = self.expr(place_expr)?;
                if rows_writebacks.iter().any(|(done, _, _)| done == &place_probe) {
                    return Err("concurrent branch rows conversions".into());
                }
                let serial = arg.hir_id.local_id.as_u32();
                let conv = self.unique_local(format!("baRowsConv{serial}"));
                let place = place_probe;
                let opt_ty = self.check.expr_ty(place_expr);
                let Some((place_tree, place_item)) = self.program.types.branch_rows(opt_ty) else {
                    return Err("branch rows boundary of an unrecognized place".into());
                };
                // The tree identity must be exact, not just the item type:
                // two node types sharing the payload type have different
                // pack/open helpers and row layouts.
                if !std::ptr::eq(place_tree, tree) {
                    return Err("branch rows boundary tree mismatch".into());
                }
                if place_item != item && !matches!(item.kind(), ty::Param(_)) {
                    return Err("branch rows boundary item mismatch".into());
                }
                let item_text = self.ty(place_item)?;
                let opt_text = self.ty(opt_ty)?;
                let pack = tree.pack.clone();
                let open = tree.open.clone();
                setup.push(format!(
                    "let {conv} = {pack}<{item_text}>(move ({place}).clone())"
                ));
                rows_writebacks.push((place, format!("{open}<{item_text}>(mut {conv})"), conv.clone()));
                conv
            } else if key.array_view(index)
                && function.effects.mutable.contains(&index)
                && let Some((place, _)) = self.mutable_array_try_into_view(arg)?
            {
                place
            } else if matches!(self.check.expr_ty_adjusted(arg).kind(), ty::Ref(_, _, hir::Mutability::Not))
                && let Some(count) = self.array_view_copy_len(arg)?
            {
                let place = self.direct_value(arg)?;
                self.array_view_snapshot(&place, count, arg)
            } else {
                self.direct_value(arg)?
            };
            if index == 0 && let Some(read) = cow_as_ref_read {
                value = format!("{read}(({value}).clone())");
            }
            let actual = self.check.expr_ty(arg);
            let expected = self.check.expr_ty_adjusted(arg);
            if let Some(tr) = dynamic(expected)
                && dynamic(actual).is_none()
            {
                if function.effects.mutable.contains(&index) {
                    return Err("mutable trait object coercion".into());
                }
                value = self.trait_object(tr, Self::trait_receiver(actual)?, &value)?;
            }
            if function.effects.mutable.contains(&index) {
                // Blood 0.0.23 requires a place for mut. A fresh receiver
                // is evaluated first in Rust, including any early exit via ?.
                // Existing places and loans must still receive writes directly.
                if index == 0
                    && payload.is_none()
                    && bound_args.is_none()
                    && !actual.is_ref()
                    && crate::types::loan_wrapper_inner(self.tcx, actual).is_none()
                    && !self.temporary_loan_roots.contains_key(&arg.hir_id)
                    && self.temporary_match_subject(arg)
                {
                    let local =
                        self.unique_local(format!("baReceiver{}", arg.hir_id.local_id.as_u32()));
                    setup.push(format!("let {local}: {} = {value}", self.ty(actual)?));
                    value = local;
                }
                value = format!("mut {value}");
            } else if index == 0
                && function.format_object == Some(crate::program::FormatObject::Render)
                && matches!(arg.kind, E::Path(_) | E::Field(..) | E::Index(..))
            {
                // The render body consumes its Copy input. Its representation
                // may own strings, even when the caller only borrows it.
                value = format!("move ({value}).clone()");
            } else if function.owned.contains(&index)
                && matches!(declared.get(index).map(|ty| ty.kind()), Some(ty::Param(param))
                    if borrowed_text.contains(&param.index))
            {
                // A Rust shared reference stays usable after Into consumes it.
                value = format!("move ({value}).clone()");
            } else if function.owned.contains(&index)
                && !matches!(arg.kind, E::Index(..))
                && !matches!(arg.kind, E::Closure(_))
                && !matches!(
                    self.check.expr_ty(arg).kind(),
                    ty::FnPtr(..) | ty::FnDef(..)
                )
            {
                // An owned call can reassign an accumulator and reuse its
                // other operands on the next iteration. Snapshot all local
                // operands of that Copy type without calling a custom Clone.
                if self.expr_local(arg).is_some()
                    && matches!(actual.kind(), ty::Param(_))
                    && args.iter().enumerate().any(|(i, operand)| {
                        function.owned.contains(&i)
                            && self.check.expr_ty(operand) == actual
                            && self.expr_local(operand).is_some()
                            && !self.fixed_local(operand)
                    })
                    && self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        actual,
                    )
                {
                    value = format!("{}.copy_value({value})", self.copy_witness(actual)?);
                }
                // A closure literal or a function value is already a fresh
                // value: blood refuses a redundant move prefix on it.
                if matches!(arg.kind, E::Path(_) | E::Field(..))
                    && matches!(self.check.expr_ty_adjusted(arg).kind(), ty::Ref(_, inner, hir::Mutability::Not)
                        if inner.has_non_region_param() && !self.program.types.is_copy(*inner))
                {
                    let name = format!("baRead_{}", function.name);
                    if key.args.is_none()
                        && args.len() == 1
                        && payload.is_none()
                        && bound_args.is_none()
                        && let Some(site) = instantiation
                        && site.len() == 1
                        && site[0].as_type() == Some(expected)
                        && let ty::Ref(_, inner, hir::Mutability::Not) = *expected.kind()
                        && self.unique_local(name.clone()) == name
                        && self.shared_dispatch(key, site, inner).is_some()
                    {
                        function.read_dispatch.set(true);
                        read_name = Some(name);
                        values.push(value);
                        continue;
                    }
                    self.fatal = true;
                    return Err("generic argument that moves".into());
                }
                if !value.starts_with("move ") {
                    value = format!("move {value}");
                }
            } else if function.owned.contains(&index)
                && matches!(arg.kind, E::Match(..))
                && !self.program.types.is_copy(actual)
            {
                // The payload bound by an arm is a view until it is moved.
                let held = self.unique_local("baMoved".into());
                value = format!(
                    "{{ let {held}: {} = {value}; move {held} }}",
                    self.ty(actual)?
                );
            } else if function.owned.contains(&index) && matches!(arg.kind, E::Index(..)) {
                // Rust only reads a value out of an index when it is Copy.
                value = format!("({value}).clone()");
            }
            values.push(value);
        }
        if function.todo.is_some() {
            if self.blocked.is_none() {
                self.blocked = Some(format!("blocked by {}", function.name));
            }
            return Ok("{ assert false }".into());
        }
        let call_index = self.calls.len();
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: args.iter().map(|x| self.origin(x)).collect(),
        });
        let mut name = read_name.as_ref().unwrap_or(&function.name);
        let mut generic_suffix = String::new();
        if let Some((_, place)) = forwarded_object {
            generic_suffix = format!("<{}>", self.ty(self.check.expr_ty(place))?);
        } else if key.args.is_none() && let Some(view) = &function.field_slice {
            if view.consumed() {
                let site = instantiation.ok_or("missing holder substitution")?;
                let storage = self.tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    ty::Unnormalized::new_wip(site.type_at(view.container)),
                ).map_err(|_| "unresolved slice holder")?;
                let ty::Slice(element) = *storage.peel_refs().kind() else {
                    return Err("unproven slice holder".into());
                };
                let projected = self.tcx.try_normalize_erasing_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    ty::EarlyBinder::bind(self.tcx, view.element).instantiate(self.tcx, site),
                ).map_err(|_| "unresolved slice element")?;
                let expected = view.args.type_at(view.container);
                if bound_args.is_none() || !storage.is_ref()
                    || crate::types::mutable_slice(storage) != crate::types::mutable_slice(expected)
                    || projected != element || function.generics.len() != 2
                {
                    return Err("unproven slice element".into());
                }
                let param = site.type_at(1 - view.container);
                generic_suffix = format!("<{}, {}>", self.ty(element)?, self.ty(param)?);
            } else if view.element.has_aliases() && (view.returns_holder() || view.returns_slice())
                && instantiation == Some(view.args) && function.generics.len() == 2
            {
                let param = view.args.type_at(1 - view.container);
                generic_suffix = format!("<{}, {}>", self.ty(view.element)?, self.ty(param)?);
            } else if view.element.has_aliases() {
                return Err("projected field slice requires specialization".into());
            } else {
                let element = instantiation
                    .and_then(|args| view.element(&self.program.types, args))
                    .ok_or("unproven slice container")?;
                if view.copied_element() && !self.tcx.type_is_copy_modulo_regions(
                    ty::TypingEnv::post_analysis(self.tcx, self.id), element,
                ) {
                    return Err("non-Copy field element".into());
                }
                generic_suffix = format!("<{}>", self.ty(element)?);
            }
        } else if key.args.is_none()
            && !function.generics.is_empty()
            && let Some(instantiation) = instantiation
        {
            let all_types: Vec<_> = instantiation.types().collect();
            let generics = self.tcx.generics_of(key.id);
            let rust_names: Vec<String> = (0..generics.count())
                .filter_map(|index| {
                    let param = generics.param_at(index, self.tcx);
                    match param.kind {
                        ty::GenericParamDefKind::Type { .. }
                            if !function.callables.contains_key(&param.index) =>
                        {
                            Some(if param.name == rustc_span::kw::SelfUpper {
                                "BaSelf".into()
                            } else {
                                type_param_name(param.name, param.index)
                            })
                        }
                        _ => None,
                    }
                })
                .collect();
            let mut types = Vec::new();
            let mut actual_types = HashMap::new();
            let mut constants = HashMap::new();
            let mut type_index = 0usize;
            for index in 0..generics.count() {
                let param = generics.param_at(index, self.tcx);
                if matches!(param.kind, ty::GenericParamDefKind::Const { .. }) {
                    let value = instantiation
                        .get(index)
                        .and_then(|arg| arg.as_const())
                        .ok_or("missing const argument")?;
                    constants.insert(type_param_name(param.name, param.index), value);
                }
                if !matches!(param.kind, ty::GenericParamDefKind::Type { .. }) {
                    continue;
                }
                if !function.callables.contains_key(&param.index) && type_index < all_types.len() {
                    types.push(all_types[type_index]);
                    actual_types.insert(param.index, all_types[type_index]);
                }
                type_index += 1;
            }
            if types.len() == rust_names.len() {
                let caller = &self.program.functions[&self.key].generics;
                let base = generic_base;
                let mut mapped = Vec::new();
                let mut type_index = 0usize;
                for declaration in &function.generics {
                    let name = base(declaration);
                    if let Some(&value) = constants.get(name) {
                        mapped.push(self.program.types.const_argument(value)?);
                    } else if type_index < rust_names.len() && name == rust_names[type_index] {
                        let actual = types[type_index];
                        if matches!(actual.kind(), ty::Slice(_)) {
                            mapped.push(self.program.types.snapshot_type(actual)?);
                        } else if self.program.types.exclusive_loan(actual).is_some()
                            && args.iter().any(|arg| {
                                matches!(*self.check.expr_ty_adjusted(arg).kind(),
                                    ty::Ref(_, inner, hir::Mutability::Mut) if inner == actual)
                            })
                        {
                            mapped.push(self.program.types.partial_view_type(actual)?);
                        } else {
                            mapped.push(self.ty(actual)?);
                        }
                        type_index += 1;
                    } else if let Some((&term, _)) = function
                        .nested_projections
                        .iter()
                        .find(|(_, (_, declared))| declared == name)
                    {
                        let projected = ty::EarlyBinder::bind(self.tcx, term)
                            .instantiate(self.tcx, instantiation)
                            .skip_normalization();
                        mapped.push(self.ty(projected)?);
                    } else if caller.iter().any(|generic| base(generic) == name)
                        && (!function.projection_sources.contains_key(name) || {
                            let same_projection = function
                                .projection_sources
                                .get(name)
                                .is_some_and(|&(owner, owner_index, item)| {
                                    actual_types.get(&owner_index).is_some_and(|implementor| {
                                        let ty::Param(actual) = implementor.kind() else {
                                            return false;
                                        };
                                        self.program.functions[&self.key]
                                            .projection_sources
                                            .get(name)
                                            .is_some_and(
                                                |&(caller_owner, caller_index, caller_item)| {
                                                    caller_owner == owner
                                                        && caller_index == actual.index
                                                        && caller_item == item
                                                },
                                            )
                                    })
                                });
                            same_projection
                        })
                    {
                        mapped.push(name.to_owned());
                    } else if let Some(&(owner, owner_index, item)) =
                        function.projection_sources.get(name)
                        && self.tcx.is_lang_item(owner, crate::LangItem::Iterator)
                        && let Some(&implementor) = actual_types.get(&owner_index)
                    {
                        let projection = if let ty::Alias(_, alias) = implementor.kind()
                            && let ty::AliasTyKind::Projection { def_id: into_iter } = alias.kind
                            && self
                                .tcx
                                .is_diagnostic_item(sym::IntoIterator, self.tcx.parent(into_iter))
                            && self.tcx.item_name(into_iter).as_str() == "IntoIter"
                            && let Some(item_assoc) = self
                                .tcx
                                .associated_items(self.tcx.parent(into_iter))
                                .in_definition_order()
                                .find(|assoc| assoc.name().as_str() == "Item")
                        {
                            // `<J::IntoIter as Iterator>::Item` is exactly
                            // `<J as IntoIterator>::Item` by the associated-type
                            // bound on IntoIterator. rustc's type-level
                            // normalizer does not unfold that bound inside a
                            // generic caller, but the equality is part of the
                            // trait contract.
                            Ty::new_projection_from_args(
                                self.tcx,
                                ty::IsRigid::No,
                                item_assoc.def_id,
                                alias.args,
                            )
                        } else {
                            Ty::new_projection(self.tcx, ty::IsRigid::No, item, [implementor])
                        };
                        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                        let normalized = self
                            .tcx
                            .try_normalize_erasing_regions(
                                env,
                                ty::Unnormalized::new_wip(projection),
                            )
                            .unwrap_or(projection);
                        let argument = match normalized.kind() {
                            ty::Param(param) => {
                                if param.name == rustc_span::kw::SelfUpper {
                                    "BaSelf".into()
                                } else {
                                    type_param_name(param.name, param.index)
                                }
                            }
                            ty::Alias(_, alias)
                                if let ty::AliasTyKind::Projection { def_id: assoc } =
                                    alias.kind
                                    && self.tcx.parent(assoc) == owner
                                    && let ty::Param(owner) = alias.args.type_at(0).kind() =>
                            {
                                // Of two equal projections, name the one the
                                // caller declares. Blood sees two declared ones
                                // as different types.
                                let equal =
                                    crate::types::projection_name(self.tcx, owner.name, assoc);
                                match implementor.kind() {
                                    ty::Param(own) => {
                                        let own =
                                            crate::types::projection_name(self.tcx, own.name, item);
                                        let declared =
                                            |name: &str| caller.iter().any(|g| base(g) == name);
                                        match (declared(&own), declared(&equal)) {
                                            (true, true) if own != equal => {
                                                return Err("equal associated types".into());
                                            }
                                            (true, _) => own,
                                            (false, true) => equal,
                                            _ => return Err("unresolved trait argument".into()),
                                        }
                                    }
                                    _ => equal,
                                }
                            }
                            _ => self.ty(normalized)?,
                        };
                        if !argument.is_empty() {
                            mapped.push(argument);
                        } else {
                            return Err("unresolved trait argument".into());
                        }
                    } else {
                        let mut projected = None;
                        'traits: for clause in self.tcx.param_env(key.id).caller_bounds() {
                            let Some(bound) = clause.as_trait_clause() else {
                                continue;
                            };
                            let tr = bound.skip_binder();
                            let ty::Param(owner) = tr.self_ty().kind() else {
                                continue;
                            };
                            if !function.traits.contains(&(tr.def_id(), owner.index)) {
                                continue;
                            }
                            let root = crate::types::projection_owner_name(owner.name, owner.index);
                            for item in crate::types::associated_types(self.tcx, tr.def_id()) {
                                if crate::types::projection_name(self.tcx, &root, item) != name {
                                    continue;
                                }
                                let args = ty::EarlyBinder::bind(self.tcx, tr.trait_ref.args)
                                    .instantiate(self.tcx, instantiation)
                                    .skip_normalization();
                                let alias = Ty::new_projection_from_args(
                                    self.tcx,
                                    ty::IsRigid::No,
                                    item,
                                    args,
                                );
                                projected = Some(
                                    self.tcx
                                        .try_normalize_erasing_regions(
                                            ty::TypingEnv::post_analysis(self.tcx, self.id),
                                            ty::Unnormalized::new_wip(alias),
                                        )
                                        .unwrap_or(alias),
                                );
                                break 'traits;
                            }
                        }
                        let Some(projected) = projected else {
                            return Err("unresolved trait argument".into());
                        };
                        mapped.push(self.ty(projected)?);
                    }
                }
                if type_index == types.len() {
                    // A forwarding call may reuse the exact same loan
                    // bounds only when all parameters and projections
                    // survive unchanged, including the visitor output.
                    if self.key.is_original()
                        && constants.is_empty()
                        && types.iter().all(|ty| matches!(ty.kind(), ty::Param(_)))
                        && mapped.iter().map(String::as_str).eq(caller.iter().map(|g| base(g)))
                        && mapped.iter().map(String::as_str).eq(function.generics.iter().map(|g| base(g)))
                    {
                        self.loan_forward = Some(key);
                    }
                    generic_suffix = format!("<{}>", mapped.join(", "));
                }
            }
        }
        if function.state_mut {
            values.push(format!("mut {}", self.program.functions[&self.key].params[args.len()].0));
        } else if function.state_input {
            values.push(format!("move {}", self.program.functions[&self.key].params[1].0));
        }
        if !function.state_methods.is_empty() || !function.loan_operations.is_empty() {
            let declared = if function.state_input || function.state_output {
                function.generics.iter()
                    .map(|param| param.split(':').next().unwrap())
                    .collect::<Vec<_>>().join(", ")
            } else if let Some(site) = instantiation
                && key.is_original() && self.key.is_original()
                && site.len() == 1 && function.generics.len() == 1
                && let Some(ty) = site[0].as_type()
                && let ty::Param(param) = ty.kind()
                && param.index == 0
                && function.state_methods.is_empty()
                && function.loan_operations.iter().all(|op| {
                    op.writeback_for(&type_param_name(param.name, param.index))
                })
            {
                // Only T varies at a writeback call. An identical T leaves
                // its provider's concrete carrier and error types intact.
                self.loan_operations.extend(function.loan_operations.iter().cloned());
                type_param_name(param.name, param.index)
            } else if let Some(site) = instantiation
                && self.propagation_edges.borrow().contains(&(key, site))
            {
                state_methods::dispatch_arguments(self.program, key, site)
                    .ok_or("unproven default witness substitution")?
            } else {
                return Err("unproven direct loan witness forwarding".into());
            };
            if generic_suffix != format!("<{declared}>") {
                return Err("non-identity state dispatch substitution".into());
            }
            generic_suffix.pop();
            if !function.state_methods.is_empty() {
                generic_suffix.push_str(", BaDispatch");
            }
            if !function.loan_operations.is_empty() {
                generic_suffix.push_str(", BaProvider");
            }
            generic_suffix.push('>');
        }
        if let Some(context) = function.caller_context {
            let Some((_, site)) = caller_site else {
                return Err("indirect track_caller context".into());
            };
            values.push(self.caller_location(site)?);
            debug_assert_eq!(function.params[context].1, "BaLocation");
        }
        let suffix = if function.effects.fails.is_empty() {
            ""
        } else {
            "?"
        };
        if let Some(site) = component_site {
            self.component_arguments(site, &function.component_ops, &mut values)?;
            self.component_calls.insert(call_index);
            name = &function.component_name;
            self.program.types.witness_declarations.borrow_mut()
                .insert(name.clone(), function.component_body.clone());
        }
        let invocation = format!("{name}{generic_suffix}({}){suffix}", values.join(", "));
        if !rows_writebacks.is_empty() || !branch_writebacks.is_empty() {
            if !uninit_writebacks.is_empty() {
                // Both writeback disciplines on one invocation would need
                // interleaved restoration ordering; reject conservatively.
                return Err("branch rows and uninit writeback composition".into());
            }
            let mut lines = setup.clone();
            // The result local must be unique even when nested conversions
            // flatten into one block scope.
            let rows_result = self.unique_local(format!(
                "baRowsResult{}",
                args.len()
            ));
            lines.push(format!("let {rows_result} = {invocation}"));
            for (place, open_expr, _) in rows_writebacks {
                lines.push(format!("{place} = {open_expr}"));
            }
            for (_, restore_match) in branch_writebacks {
                lines.push(restore_match);
            }
            lines.push(rows_result);
            return Ok(block(&lines));
        }
        if !uninit_writebacks.is_empty() {
            let result = self.unique_local(format!("baOutResult{}", values.len()));
            let mut lines = setup;
            lines.push(format!("let {result} = {invocation}"));
            for (place, blood, temporary) in uninit_writebacks {
                lines.push(format!("{place} = Option<{blood}>.Some({temporary})"));
            }
            lines.push(result);
            return Ok(block(&lines));
        }
        Ok(with_setup(setup, invocation))
    }

    // A std Range value cannot be represented in Blood, but a slice such as
    // `text[self.range()]` can be inlined when `range()` is exactly the pair
    // of `start` and `end` fields on its receiver.
    pub(super) fn inline_range(&mut self, index: &'tcx Expr<'tcx>) -> Option<String> {
        let range = self.check.expr_ty(index).ty_adt_def()?;
        if !self.tcx.is_lang_item(range.did(), LangItem::Range) {
            return None;
        }
        let E::MethodCall(_, receiver, [], _) = index.kind else {
            return None;
        };
        if !matches!(receiver.kind, E::Path(_)) {
            return None;
        }
        let id = self.check.type_dependent_def_id(index.hir_id)?;
        let target = self.resolve(id, index.hir_id);
        if !target.is_local() {
            return None;
        }
        let local = target.expect_local();
        let body = self.tcx.hir_body_owned_by(local);
        let [param] = body.params else {
            return None;
        };
        let PatKind::Binding(_, key, _, None) = param.pat.kind else {
            return None;
        };
        let mut tail = body.value;
        loop {
            match tail.kind {
                E::Block(block, None) if block.stmts.is_empty() && block.expr.is_some() => {
                    tail = block.expr.unwrap();
                }
                E::DropTemps(inner) | E::Use(inner, _) => tail = inner,
                _ => break,
            }
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
            return None;
        };
        if fields.len() != 2 {
            return None;
        }
        let check = self.tcx.typeck(local);
        let mut bounds = Vec::new();
        for field in fields {
            let name = field.ident.name.as_str();
            if !matches!(name, "start" | "end") {
                return None;
            }
            let E::Field(mut base, field_name) = field.expr.kind else {
                return None;
            };
            if field_name.name != field.ident.name {
                return None;
            }
            loop {
                match base.kind {
                    E::DropTemps(inner) | E::Use(inner, _) | E::Unary(UnOp::Deref, inner) => {
                        base = inner;
                    }
                    _ => break,
                }
            }
            let E::Path(ref path) = base.kind else {
                return None;
            };
            if !matches!(check.qpath_res(path, base.hir_id), Res::Local(id) if id == key) {
                return None;
            }
            bounds.push(name.to_owned());
        }
        if bounds
            .iter()
            .filter(|name| name.as_str() == "start")
            .count()
            != 1
            || bounds.iter().filter(|name| name.as_str() == "end").count() != 1
        {
            return None;
        }
        let receiver = self.expr(receiver).ok()?;
        Some(format!("{receiver}.start..{receiver}.end"))
    }

    // A local Result call normally propagates with '?'. When the caller
    // inspects it, capture only that call's failure, preserving argument effects.

    // A Result whose error type depends on type parameters or borrows is a
    // real Blood std.Result value, not a fail-channel capture.
    // The channel error type of the enclosing function, region-erased for
    // comparison with constructed error types.
    pub(super) fn channel_error_ty(&self) -> Option<Ty<'tcx>> {
        let output = normalized_signature(self.tcx, self.key).ok()?.output();
        let (_, error) = result_parts(self.tcx, output)?;
        Some(self.tcx.erase_and_anonymize_regions(error))
    }

    pub(super) fn value_result_ty(&self, ty: Ty<'tcx>) -> bool {
        let Some((_, error)) = result_parts(self.tcx, ty) else {
            return false;
        };
        self.program.types.error_needs_value(error)
    }

    // Does this expression produce a std.Result value rather than riding a
    // fail channel? Type parameters and borrows force the value world; at
    // concrete instantiations the callee's mode decides.
    pub(super) fn expr_is_value_result(&self, expr: &Expr<'tcx>) -> bool {
        if self.value_result_ty(self.check.expr_ty(expr)) {
            return true;
        }
        // Each non-exit arm captures its Result before the match joins.
        // A following question mark must unpack that value only once.
        if matches!(
            expr.kind,
            E::Path(_) | E::Field(..) | E::Index(..) | E::Unary(hir::UnOp::Deref, _)
                | E::Match(_, _, hir::MatchSource::Normal)
        ) {
            return true;
        }
        // Result-bearing Iterator::collect is lowered by the iterator module
        // as a std.Result value, not as a call on the enclosing fail channel.
        if matches!(expr.kind, E::MethodCall(..))
            && self.iterator_method(expr, "collect")
            && result_parts(self.tcx, self.check.expr_ty(expr)).is_some()
        {
            return true;
        }
        let callee = match expr.kind {
            E::Call(fun, _) => match self.check.expr_ty(fun).kind() {
                ty::FnDef(id, _) => Some(*id),
                _ => None,
            },
            E::MethodCall(..) => self.check.type_dependent_def_id(expr.hir_id),
            _ => None,
        };
        if let Some(id) = callee {
            // A trait declaration and its selected impl have different
            // DefIds. Inspect the impl's generic definition: a projected
            // error stays a value even when the instance normalizes it.
            let id = if self.tcx.trait_of_assoc(id).is_some()
                && let E::MethodCall(..) = expr.kind
                && !self.check.node_args(expr.hir_id).has_non_region_param()
                && let Ok(Some(instance)) = ty::Instance::try_resolve(
                    self.tcx,
                    ty::TypingEnv::post_analysis(self.tcx, self.id),
                    id,
                    self.check.node_args(expr.hir_id),
                )
            {
                instance.def_id()
            } else {
                id
            };
            if let Some(function) = self
                .program
                .functions
                .iter()
                .find_map(|(key, function)| (key.id == id).then_some(function))
            {
                return function.error_value;
            }
        }
        false
    }

    pub(super) fn capture_result(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        if let Some(parsed) = self.float_parse_result(expr)? {
            return Ok(parsed);
        }
        if let Some(code) = self.trait_operation(expr, true) {
            return code;
        }
        if let E::Call(fun, args) = expr.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
        {
            let enclosing = self.tcx.parent(self.id);
            if self.key.args.is_none()
                && matches!(self.tcx.def_kind(enclosing), DefKind::Trait)
                && self.tcx.trait_of_assoc(id) == Some(enclosing)
            {
                return self.call_operation(
                    expr,
                    enclosing,
                    id,
                    &args.iter().collect::<Vec<_>>(),
                    true,
                );
            }
        }
        if let E::MethodCall(_, receiver, args, _) = expr.kind
            && let Some(tr) = dynamic(self.check.expr_ty(receiver))
        {
            let method = self
                .check
                .type_dependent_def_id(expr.hir_id)
                .ok_or("unresolved method")?;
            let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
            return self.dispatch(tr, method, &all, true);
        }
        if self.value_result_ty(self.check.expr_ty(expr)) {
            return self.raw_result(expr);
        }
        let constructor = matches!(expr.kind, E::Call(fun, _)
            if matches!(*self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                if matches!(self.tcx.def_kind(id), DefKind::Ctor(..))));
        if constructor || !matches!(expr.kind, E::Call(..) | E::MethodCall(..)) {
            // Every stored Result is std.Result-shaped regardless of the
            // error type or the enclosing mode: the representation is
            // uniform, so locals, parameters, fields and bindings all pass
            // through as the values they already are.
            return self.expr(expr);
        }
        let start = self.calls.len();
        let code = self.raw_result(expr)?;
        // Standard library calls already produce values. So does every
        // combinator lowered to a std.Result value: the registration is a
        // side effect of its emission, while the fail-channel invocations
        // inside it still record calls, so the call count alone cannot
        // tell the two worlds apart.
        if (self.calls.len() == start || self.std_results.contains(&expr.hir_id))
            && !code.ends_with('?')
        {
            return Ok(code);
        }
        let captured = self.capture_invocation(start, code)?;
        if !self.channel_capture(start) {
            return Ok(captured);
        }
        // Normalize the capture into a plain std.Result value: the channel
        // payload rides inside the nominal wrapper, while every value-world
        // producer yields the raw error. Unwrapping here makes the two
        // representations indistinguishable downstream, so observers never
        // need to know which world produced the value. The typed local pins
        // the constructor owner for the checker.
        let result_ty = self.ty(self.check.expr_ty(expr))?;
        self.normalize_capture(captured, result_ty)
    }

    pub(super) fn normalize_capture(&mut self, captured: String, result_ty: String) -> Code {
        let held = self.unique_local("baCap".into());
        let ok = self.unique_local("baCapOk".into());
        let err = self.unique_local("baCapErr".into());
        Ok(block(&[
            format!(
                "let {held}: {result_ty} = (match {captured} {{ .Ok({ok}) => .Ok({ok}), .Err({err}) => .Err({err}.value) }})"
            ),
            held,
        ]))
    }

    pub(super) fn channel_capture(&self, start: usize) -> bool {
        self.calls[start..].last().is_some_and(|call| {
            let function = &self.program.functions[&call.target];
            !function.error_value && function.error.is_some()
        })
    }

    pub(super) fn capture_invocation(&mut self, start: usize, code: String) -> Code {
        let call = self.calls[start..].last_mut().ok_or("non-local Result")?;
        if self.program.functions[&call.target].error_value {
            // A value-mode callee already yields the std.Result value: no
            // channel capture is needed or possible.
            return Ok(code);
        }
        if self.program.functions[&call.target].error.is_none() {
            return Err("non-Result call".into());
        }
        if let Some(invocation) = code.strip_suffix('?') {
            call.handles_error = true;
            return Ok(format!("(try {invocation})"));
        }
        // A mutable temporary receiver is materialized before the invocation,
        // so the emitted value is a block whose last statement is the call.
        // Capture that trailing invocation in place; the receiver setup keeps
        // Rust's evaluation order and the temporary is still written before
        // either success or failure is converted to a Result value.
        if let Some(body) = code
            .strip_prefix("{\n")
            .and_then(|text| text.strip_suffix("\n}"))
            && let Some(split) = body.rfind('\n')
        {
            let (prefix, last) = body.split_at(split + 1);
            let indent = last.len() - last.trim_start().len();
            if let Some(invocation) = last.trim_start().strip_suffix('?')
                && !invocation.contains('\n')
            {
                call.handles_error = true;
                return Ok(format!(
                    "{{\n{prefix}{}(try {invocation})\n}}",
                    " ".repeat(indent)
                ));
            }
        }
        Err("indirect Result".into())
    }

    fn dispatch(
        &mut self,
        tr: DefId,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
        capture: bool,
    ) -> Code {
        let name = self.program.types.name(tr)?;
        let receiver = self.expr(args[0])?;
        let mut cases = Vec::new();
        let mut targets = Vec::new();
        let tcx = self.tcx;
        let owner = tcx.trait_of_assoc(method).ok_or("default trait method")?;
        if !crate::types::trait_includes(tcx, tr, owner) {
            return Err("default trait method".into());
        }
        for &imp in &self.program.types.implementations[&tr] {
            // A supertrait owns a separate impl block, including any
            // overrides. Match the concrete Self, retaining the subtrait
            // enum variant for the receiver and its writeback.
            let method_impl = if owner == tr {
                imp
            } else {
                let self_ty = tcx.type_of(imp).instantiate_identity().skip_normalization();
                self.program.types.implementations
                    .get(&owner)
                    .ok_or("default trait method")?
                    .iter()
                    .copied()
                    .find(|&candidate| {
                        tcx.type_of(candidate).instantiate_identity().skip_normalization() == self_ty
                    })
                    .ok_or("default trait method")?
            };
            let explicit = tcx.impl_item_implementor_ids(method_impl).get(&method);
            if (owner != tr || explicit.is_none())
                && (tcx.generics_of(method).count() != 1
                    || !matches!(
                        normalized_signature(tcx, Key::original(method))?.inputs()[0].kind(),
                        ty::Ref(_, inner, _) if *inner == tcx.types.self_param
                    ))
            {
                return Err("default trait method".into());
            }
            let target = if let Some(&id) = explicit {
                Key::original(id)
            } else {
                // The enum variant fixes Self. Resolve just this variant's
                // inherited body, so nested calls see its concrete overrides.
                if !tcx.defaultness(method).has_value()
                    || !self.program.functions.contains_key(&Key::original(method))
                {
                    return Err("default trait method".into());
                }
                let site = tcx
                    .impl_trait_ref(method_impl)
                    .instantiate_identity()
                    .skip_normalization()
                    .args;
                let instance = ty::Instance::try_resolve(
                    tcx,
                    ty::TypingEnv::fully_monomorphized(),
                    method,
                    site,
                )
                .ok()
                .flatten()
                .filter(|instance| instance.def_id() == method)
                .ok_or("default trait method")?;
                Key {
                    id: method,
                    args: Some(instance.args),
                    array_views: 0,
                }
            };
            targets.push((imp, target));
        }
        // Moving the enum requires restoring its payload on every branch,
        // even when just one implementor uses interior mutability.
        let mutable = targets.iter().any(|(_, target)| {
            self.program
                .functions
                .get(target)
                .is_some_and(|f| f.effects.mutable.contains(&0))
        });
        // A numeric cast is evaluated once, inside the selected branch.
        // Its operand must still be safe before the receiver is restored.
        let pure_value = |arg: &Expr<'tcx>| {
            Self::pure_projection(arg)
                || matches!(arg.kind, E::Cast(value, _)
                    if self.check.expr_ty(arg).is_numeric()
                        && self.check.expr_ty(value).is_numeric()
                        && Self::pure_projection(value))
        };
        let pure_argument = |arg: &&Expr<'tcx>| {
            pure_value(arg)
                || matches!(arg.kind, E::Call(fun, fields)
                    if matches!(self.check.expr_ty(fun).kind(), ty::FnDef(id, _)
                        if matches!(self.tcx.def_kind(*id), DefKind::Ctor(..)))
                        && fields.iter().all(pure_value))
        };
        if mutable
            && (owner != tr || targets.iter().any(|(_, target)| target.args.is_some()))
            && (!matches!(args[0].kind, E::Path(_)) || !args[1..].iter().all(pure_argument))
        {
            // A computed receiver could run twice on restore. An early
            // return in an argument could skip restoration altogether.
            return Err("mutable default dispatch expression".into());
        }
        for (imp, target) in targets {
            let variant = self.ty(self
                .tcx
                .type_of(imp)
                .instantiate_identity()
                .skip_normalization())?;
            let start = self.calls.len();
            let mut call = self.invoke(target, args, Some("baPayload"))?;
            // Catch the selected method in each arm. Failures evaluating
            // the arguments still propagate to the enclosing function.
            if capture {
                call = self.capture_invocation(start, call)?;
                if self.channel_capture(start) {
                    let output = normalized_signature(self.tcx, target)?.output();
                    let result_ty = self.ty(output)?;
                    call = self.normalize_capture(call, result_ty)?;
                }
            }
            let effects = &self.program.functions[&target].effects;
            if mutable {
                let restore = format!("{receiver} = {name}.As{variant}(move baPayload)");
                let on_error = if effects.fails.is_empty() {
                    String::new()
                } else {
                    format!("errdefer {{ {restore} }}\n")
                };
                call = block(&[
                    format!("{on_error}let baReturn = {call}"),
                    restore,
                    "baReturn".into(),
                ]);
            }
            cases.push(format!(".As{variant}(baPayload) => {call}"));
        }
        if self
            .program
            .types
            .global_objects
            .values()
            .any(|&id| id == tr)
        {
            if mutable || capture {
                return Err("mutable or fallible global object dispatch".into());
            }
            cases.push(self.host_dispatch(tr, method, &args[1..])?);
        }
        let mode = if mutable { "move " } else { "" };
        Ok(format!("match {mode}{receiver} {{ {} }}", cases.join(", ")))
    }

    // Only built-in dereference of a mutable callback binding is a pure
    // callee. Computed paths and user-defined Deref may have effects.
    fn deref_callback(&self, fun: &'tcx Expr<'tcx>) -> Option<&'tcx Expr<'tcx>> {
        if let E::Unary(UnOp::Deref, inner) = fun.kind
            && matches!(inner.kind, E::Path(_))
            && let ty::Ref(_, target, hir::Mutability::Mut) = self.check.expr_ty(inner).kind()
            && let ty::Param(param) = target.kind()
            && self.program.functions[&self.key]
                .callables
                .contains_key(&param.index)
        {
            return Some(inner);
        }
        None
    }

    // A resolved FnDef identifies the target, but evaluating its expression
    // can still have effects. Rust runs those before evaluating any argument.
    pub(super) fn with_callee(
        &mut self,
        mut fun: &'tcx Expr<'tcx>,
        emit: impl FnOnce(&mut Self) -> Code,
    ) -> Code {
        let mut lines = Vec::new();
        while let E::Block(body, None) = fun.kind {
            lines.extend(self.statement_lines(body)?);
            fun = body.expr.ok_or("missing callee")?;
        }
        if !matches!(fun.kind, E::Path(_)) && self.deref_callback(fun).is_none() {
            // Function-pointer values are bound and called by fn_pointer_call,
            // which already evaluates the callee before the arguments.
            if matches!(self.check.expr_ty(fun).kind(), ty::FnPtr(..)) && lines.is_empty() {
                return emit(self);
            }
            return Err("computed callee".into());
        }
        let call = emit(self)?;
        if lines.is_empty() {
            return Ok(call);
        }
        lines.push(call);
        Ok(block(&lines))
    }

    // FnOnce consumes the whole callback. The wrapper must have no remaining
    // fields or destructor, and argument evaluation cannot exit before the
    // transfer. Leave partially moved aggregates and reborrows unsupported.
    fn consuming_callback(
        &self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> bool {
        let E::Field(base, _) = fun.kind else {
            return false;
        };
        let Some(def) = self.check.expr_ty(base).ty_adt_def() else {
            return false;
        };
        if !def.is_struct()
            || def.has_dtor(self.tcx)
            || def.non_enum_variant().fields.len() != 1
            || !self.check.expr_adjustments(base).is_empty()
            || !self.is_body_tail(e)
            || !args.iter().all(|arg| {
                self.check.expr_adjustments(arg).is_empty()
                    && (matches!(arg.kind, E::Lit(_))
                        || (matches!(arg.kind, E::Path(_)) && self.place_root(arg).is_some()))
            })
        {
            return false;
        }
        match base.kind {
            E::Path(ref path) => {
                let Res::Local(root) = self.check.qpath_res(path, base.hir_id) else {
                    return false;
                };
                let body = self.tcx.hir_body_owned_by(self.id.expect_local());
                body.params.iter().enumerate().any(|(i, param)| {
                    param.pat.hir_id == root && self.program.functions[&self.key].owned.contains(&i)
                })
            }
            E::Call(ctor, _) => matches!(self.check.expr_ty(ctor).kind(), ty::FnDef(id, _)
                if matches!(self.tcx.def_kind(*id), DefKind::Ctor(..))),
            E::Struct(..) => true,
            _ => false,
        }
    }

    pub(super) fn stored_callback(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let method = self
            .check
            .type_dependent_def_id(e.hir_id)
            .ok_or("stored callback")?;
        let owner = self
            .tcx
            .trait_of_assoc(method)
            .ok_or("stored callback trait")?;
        let reference = ty::TraitRef::new(self.tcx, owner, self.check.node_args(e.hir_id));
        let (name, kind, inputs) = crate::program::field_callback::witness(self.tcx, reference)
            .ok_or("unsupported callback field")?;
        let receiver_ty = self.check.expr_ty(fun);
        // With a fixed &mut F binding rustc can select F::call_mut through
        // builtin deref. Blood's mut parameter already names the same slot.
        let forwarded = kind == ty::ClosureKind::FnMut
            && self.fixed_local(fun)
            && matches!(receiver_ty.kind(), ty::Ref(_, inner, hir::Mutability::Mut)
                if *inner == reference.self_ty() && matches!(inner.kind(), ty::Param(_)));
        if (!forwarded && reference.self_ty() != receiver_ty) || inputs.len() != args.len() {
            return Err("callback receiver adjustment".into());
        }
        let mode = match kind {
            ty::ClosureKind::Fn => "",
            ty::ClosureKind::FnMut => "mut ",
            ty::ClosureKind::FnOnce if self.consuming_callback(e, fun, args) => "move ",
            ty::ClosureKind::FnOnce => return Err("unproven FnOnce field transfer".into()),
        };
        let mut lines = Vec::new();
        let receiver = if self.local_field_place(fun) {
            self.expr(fun)?
        } else {
            let E::Field(base, field) = fun.kind else {
                return Err("computed callback owner".into());
            };
            let owner_ty = self.check.expr_ty(base);
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            // Only rvalues introduce a new owner. An index or dereference
            // would instead require borrowing the original field in place.
            if !matches!(base.kind, E::Call(..) | E::Struct(..) | E::MethodCall(..))
                || !self.check.expr_adjustments(base).is_empty()
                || !owner_ty.ty_adt_def().is_some_and(|def| def.is_struct())
                || (kind != ty::ClosureKind::FnOnce && owner_ty.needs_drop(self.tcx, env))
            {
                return Err("computed callback owner".into());
            }
            let temp = self.unique_local("baOwner".into());
            lines.push(format!(
                "let {temp}: {} = {}",
                self.ty(owner_ty)?,
                self.expr(base)?
            ));
            format!("{temp}.{}", ident(field))
        };
        let mut values = vec![format!("{mode}{receiver}")];
        for (arg, input) in args.iter().zip(inputs) {
            if let ty::Ref(_, inner, hir::Mutability::Mut) = input.kind() {
                // A fixed mutable slice binding can be reborrowed for this
                // invocation. Preserve its backing storage on both Result arms.
                if inner.is_slice()
                    && self.fixed_local(arg)
                    && self.check.expr_ty(arg) == input
                    && self.check.expr_ty_adjusted(arg) == input
                    && self.mutable_range_alias(arg).is_none()
                    && self.mutable_slice_chunk(arg).is_none()
                {
                    values.push(format!("mut {}", self.expr(arg)?));
                    continue;
                }
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, place) = arg.kind else {
                    return Err("callback reborrow".into());
                };
                if !self.local_field_place(place) || self.check.expr_ty(place) != *inner {
                    return Err("computed mutable callback argument".into());
                }
                values.push(format!("mut {}", self.expr(place)?));
                continue;
            }
            // FnMut and FnOnce witnesses can consume affine inputs.
            // Copy explicitly when Rust supplies a copy instead.
            let copy = self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                input,
            );
            let value = self.expr(arg)?;
            let value = if input.is_ref() || (kind == ty::ClosureKind::Fn && copy) {
                value
            } else if kind == ty::ClosureKind::Fn {
                return Err("owned shared callback input".into());
            } else if copy {
                let temp = self.unique_local("baCopy".into());
                format!("{{ let {temp}: {} = {value}; {temp}.clone() }}", self.ty(input)?)
            } else {
                format!("move {value}")
            };
            values.push(value);
        }
        self.propagated_refs.borrow_mut().push(reference);
        // The witness transports the Rust error as data. The enclosing
        // result conversion handles channel returns and the ? operator.
        if result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
            self.std_results.insert(e.hir_id);
        }
        let call = format!("{name}.invoke({})", values.join(", "));
        if lines.is_empty() {
            return Ok(call);
        }
        lines.push(call);
        Ok(block(&lines))
    }

    // Pure reads and arithmetic on them have no side effects and can inline
    // into a call: evaluation order against the other arguments is unobservable.
    fn pure_projection(expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Path(_) | E::Lit(_) => true,
            E::Field(base, _) => Self::pure_projection(base),
            E::Index(base, index, _) => Self::pure_projection(base) && Self::pure_projection(index),
            E::Binary(_, left, right) => {
                Self::pure_projection(left) && Self::pure_projection(right)
            }
            E::Unary(_, inner) => Self::pure_projection(inner),
            E::Use(inner, _) | E::DropTemps(inner) => Self::pure_projection(inner),
            _ => false,
        }
    }

    // A pointer reading shared elements needs a Freeze witness when the
    // elements are generic. Restrict this to direct slice/Vec projections
    // with plain indices and no intervening argument effects.
    fn shared_pointer_reads(&self, fun: &'tcx Expr<'tcx>, args: &'tcx [Expr<'tcx>]) -> bool {
        (self.fixed_local(fun) || (matches!(fun.kind, E::Field(..)) && self.local_field_place(fun)))
            && args.iter().all(|arg| {
                let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, place) = arg.kind else {
                    return false;
                };
                let E::Index(base, index, _) = place.kind else {
                    return false;
                };
                let ty = self.check.expr_ty(base).peel_refs();
                self.local_field_place(base)
                    && (ty.is_slice() || ty.is_array()
                        || ty.ty_adt_def().is_some_and(|d| self.tcx.is_diagnostic_item(sym::Vec, d.did())))
                    && self.check.expr_ty(index).is_usize()
                    && matches!(index.kind, E::Lit(_) | E::Path(_))
                    && self.check.expr_ty(arg) == self.check.expr_ty_adjusted(arg)
            })
    }

    // A call through a function-pointer value binds the callee first (Rust
    // evaluates it before the arguments). Shared references are read borrows
    // of the original places, so no Clone or Drop is introduced.
    pub(super) fn fn_pointer_call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let callee_ty = self.check.expr_ty(fun).peel_refs();
        let ty::FnPtr(..) = callee_ty.kind() else {
            return Err("fn pointer callee".into());
        };
        let n = e.hir_id.local_id.as_u32();
        let copy_projections = args.iter().any(|arg| matches!(arg.kind, E::Field(..) | E::Index(..)))
            && args.iter().all(|arg| {
                let ty = self.check.expr_ty(arg);
                !ty.is_ref()
                    && ty == self.check.expr_ty_adjusted(arg)
                    && self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        ty,
                    )
            });
        let mut lines = Vec::new();
        let callee = if copy_projections && self.fixed_local(fun) {
            // Keep the original parameter's borrow contract: rebinding a
            // generic fn pointer makes Blood tie its output to local inputs.
            self.expr(fun)?
        } else {
            let name = self.unique_local(format!("baCallee{n}"));
            lines.push(format!(
                "let {name}: {} = {}",
                self.ty(callee_ty)?,
                self.expr(fun)?
            ));
            name
        };
        // Inlined locals are read at the call, after every bound argument has
        // run: a bound argument could have changed them by then.
        let by_value = |arg: &Expr<'tcx>| !self.check.expr_ty(arg).is_ref();
        if !copy_projections && args.iter().any(|arg| by_value(arg) && matches!(arg.kind, E::Path(_)))
            && args.iter().any(|arg| by_value(arg) && !Self::pure_projection(arg))
        {
            return Err("fn pointer argument order".into());
        }
        let mut names = Vec::new();
        let mut immediate = Vec::new();
        for (index, arg) in args.iter().enumerate() {
            let arg_ty = self.check.expr_ty(arg);
            let mut place = arg;
            let mut referent = None;
            if let ty::Ref(_, inner, _) = arg_ty.kind() {
                referent = Some(*inner);
                while let E::AddrOf(_, _, inner_expr) = place.kind {
                    place = inner_expr;
                }
            }
            if referent.is_some() {
                // Reference arguments pass as read borrows of the place, which
                // is exact for the read-only use a non-capturing callee makes
                // of them. Only pure projections can inline into the call: an
                // effectful referent would need a copying temporary.
                let pure = Self::pure_projection(place);
                let element = self.check.expr_ty(place);
                if !element.is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id)) {
                    let output = self.check.expr_ty(e);
                    let ordering = output.ty_adt_def().is_some_and(|d| {
                        Some(d.did()) == self.tcx.lang_items().ordering_enum()
                    });
                    if !matches!(element.kind(), ty::Param(_))
                        || !self.shared_pointer_reads(fun, args)
                        || !(output.is_primitive() || ordering)
                    {
                        return Err("fn pointer to shared mutable state".into());
                    }
                    let freeze = self.tcx.lang_items().freeze_trait().ok_or("Freeze trait")?;
                    self.propagated_refs
                        .borrow_mut()
                        .push(ty::TraitRef::new(self.tcx, freeze, [element]));
                }
                let forwarding = matches!(place.kind, E::Path(_))
                    && place.hir_id == arg.hir_id
                    && matches!(arg_ty.kind(), ty::Ref(_, _, hir::Mutability::Not));
                if (!pure || place.hir_id == arg.hir_id) && !forwarding {
                    return Err("fn pointer reference argument".into());
                }
                immediate.push(self.expr(place)?);
            } else if !copy_projections && Self::pure_projection(arg) && matches!(arg.kind, E::Path(_)) {
                // Only plain local reads inline: a projection into a mutably
                // borrowed owner (a field or an element of self) would hold a
                // read borrow of it across the call and clash with the owner's
                // mutation in the same body.
                immediate.push(self.expr(arg)?);
            } else {
                let mut cursor = arg;
                while let E::Use(inner, _) | E::DropTemps(inner) = cursor.kind {
                    cursor = inner;
                }
                let projection = matches!(cursor.kind, E::Field(..) | E::Index(..));
                if projection && !copy_projections {
                    // A projection temporary would borrow its owner across the
                    // call and clash with the owner's mutation in the same body.
                    return Err("fn pointer projection argument".into());
                }
                immediate.push(String::new());
                let mut text = self.expr(arg)?;
                if copy_projections && matches!(cursor.kind, E::Field(..) | E::Index(..) | E::Path(_)) {
                    text = format!("({text}).clone()");
                }
                let name = self.unique_local(format!("baFpArg{n}_{index}"));
                lines.push(format!(
                    "let {name}: {} = {text}",
                    self.ty(self.check.expr_ty_adjusted(arg))?
                ));
                names.push((index, name));
            }
        }
        let final_args: Vec<String> = immediate
            .iter()
            .enumerate()
            .map(|(index, imm)| {
                if imm.is_empty() {
                    names
                        .iter()
                        .find(|(i, _)| *i == index)
                        .map(|(_, n)| n.clone())
                        .unwrap_or_default()
                } else {
                    imm.clone()
                }
            })
            .collect();
        let call = format!("{callee}({})", final_args.join(", "));
        let result = self.check.expr_ty(e);
        if result_parts(self.tcx, result).is_some() {
            self.std_results.insert(e.hir_id);
        }
        // A stored pointer has no borrow contract in Blood. Its result may
        // otherwise be tied to the argument temporaries even for Rust Copy
        // values. Transfer the returned value before their scope ends.
        if matches!(fun.kind, E::Field(..))
            && matches!(result.kind(), ty::Param(_))
            && self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                result,
            )
        {
            let owner = self.tcx.lang_items().copy_trait().ok_or("Copy trait")?;
            self.propagated_refs.borrow_mut().push(ty::TraitRef::new(self.tcx, owner, [result]));
            let witness = crate::types::trait_name(self.tcx, owner);
            lines.push(format!("{witness}.copy_result(move {call})"));
        } else {
            lines.push(call);
        }
        Ok(block(&lines))
    }

    // A newly owned RefCell has no outstanding loans. Use the structural
    // layout already emitted for external records, checking the flag and
    // payload by rustc identity before constructing either field.
    fn owned_refcell(&mut self, cell: Ty<'tcx>, value: &'tcx Expr<'tcx>) -> Code {
        let tcx = self.tcx;
        let ty::Adt(def, args) = *cell.kind() else {
            return Err("RefCell type".into());
        };
        let payload = args.type_at(0);
        if self.program.types.borrowed(payload) || self.check.expr_ty(value) != payload {
            return Err("RefCell payload".into());
        }
        let fields = &def.non_enum_variant().fields;
        let [flag, data] = fields.raw.as_slice() else {
            return Err("RefCell layout".into());
        };
        let ty::Adt(storage, inner) = *data.ty(tcx, args).skip_normalization().kind() else {
            return Err("RefCell storage".into());
        };
        if !matches!(*flag.ty(tcx, args).skip_normalization().kind(), ty::Adt(d, a)
                if tcx.is_diagnostic_item(sym::Cell, d.did()) && a.type_at(0) == tcx.types.isize)
            || !tcx.is_lang_item(storage.did(), LangItem::UnsafeCell)
            || inner.type_at(0) != payload
        {
            return Err("unsupported RefCell layout".into());
        }
        let [entry] = storage.non_enum_variant().fields.raw.as_slice() else {
            return Err("UnsafeCell layout".into());
        };
        if entry.ty(tcx, inner).skip_normalization() != payload {
            return Err("UnsafeCell payload".into());
        }
        Ok(format!(
            "{} {{ {}: 0, {}: {} {{ {}: {} }} }}",
            self.ty(cell)?,
            ident(flag.name),
            ident(data.name),
            self.ty(data.ty(tcx, args).skip_normalization())?,
            ident(entry.name),
            self.value(value)?
        ))
    }

    // A one-argument constructor whose body is only an adaptor struct with
    // `None` fields and `argument.into_iter()` fields can be specialized at a
    // call site whose input is already an Iterator. Rust's blanket
    // `IntoIterator for Iterator` implementation is the identity, so this is
    // not a narrower rewrite of the generic function: it is the exact instance
    // selected at that call site, and avoids a witness Blood cannot express.
    fn iterator_identity_constructor(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        if !id.is_local() || args.len() != 1 {
            return Ok(None);
        }
        let input_ty = self.check.expr_ty_adjusted(&args[0]).peel_refs();
        let Some(iterator) = self.tcx.lang_items().iterator_trait() else {
            return Ok(None);
        };
        // Fuse is itself an iterator exactly when its inner iterator is, so
        // the blanket identity remains the instance selected through adapters.
        let mut iterator_ty = input_ty;
        let iterator_input = loop {
            match iterator_ty.kind() {
                ty::Param(param) => {
                    break self.program.functions[&self.key]
                        .traits
                        .contains(&(iterator, param.index));
                }
                ty::Alias(_, alias) if let ty::AliasTyKind::Projection { def_id } = alias.kind => {
                    break self.tcx.is_diagnostic_item(sym::IntoIterator, self.tcx.parent(def_id))
                        && self.tcx.item_name(def_id).as_str() == "IntoIter";
                }
                ty::Adt(_, args) if crate::types::is_std_iter_fuse(self.tcx, iterator_ty) => {
                    iterator_ty = args.type_at(0).peel_refs();
                }
                _ => break false,
            }
        };
        if !iterator_input {
            return Ok(None);
        }
        let Some(body) = self.tcx.hir_maybe_body_owned_by(id.expect_local()) else {
            return Ok(None);
        };
        if body.params.len() != 1 {
            return Ok(None);
        }
        let hir::PatKind::Binding(
            hir::BindingMode::NONE | hir::BindingMode::MUT,
            input_key,
            _,
            None,
        ) = body.params[0].pat.kind
        else {
            return Ok(None);
        };
        let mut tail = body.value;
        while let E::DropTemps(inner) | E::Use(inner, _) = tail.kind {
            tail = inner;
        }
        if let E::Block(block, None) = tail.kind {
            if !block.stmts.is_empty() {
                return Ok(None);
            }
            let Some(expr) = block.expr else {
                return Ok(None);
            };
            tail = expr;
            while let E::DropTemps(inner) | E::Use(inner, _) = tail.kind {
                tail = inner;
            }
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = tail.kind else {
            return Ok(None);
        };
        let callee_check = self.tcx.typeck_body(body.id());
        let mut has_into_iter = false;
        for field in fields {
            let mut value = field.expr;
            while let E::DropTemps(inner) | E::Use(inner, _) = value.kind {
                value = inner;
            }
            if let E::Path(ref path) = value.kind
                && let Some(ctor) = callee_check.qpath_res(path, value.hir_id).opt_def_id()
                && self
                    .tcx
                    .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionNone)
            {
                continue;
            }
            if let E::MethodCall(_, receiver, [], _) = value.kind
                && let Some(method) = callee_check.type_dependent_def_id(value.hir_id)
                && self
                    .tcx
                    .trait_of_assoc(method)
                    .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::IntoIterator, tr))
            {
                let mut receiver = receiver;
                while let E::DropTemps(inner) | E::Use(inner, _) = receiver.kind {
                    receiver = inner;
                }
                if let E::Path(hir::QPath::Resolved(_, path)) = receiver.kind
                    && matches!(path.res, Res::Local(key) if key == input_key)
                {
                    has_into_iter = true;
                    continue;
                }
            }
            return Ok(None);
        }
        if !has_into_iter {
            return Ok(None);
        }
        let output = self.ty(self.check.expr_ty(e))?;
        let serial = e.hir_id.local_id.as_u32();
        let input = self.unique_local(format!("baAdapterInput{serial}"));
        let input_value = self.value(&args[0])?;
        let mut values = Vec::new();
        for field in fields {
            let mut value = field.expr;
            while let E::DropTemps(inner) | E::Use(inner, _) = value.kind {
                value = inner;
            }
            let value = if matches!(value.kind, E::MethodCall(..)) {
                format!("move {input}")
            } else {
                ".None".to_owned()
            };
            values.push(format!("{}: {value}", field.ident.name.as_str()));
        }
        return Ok(Some(block(&[
            format!("let {input} = {input_value}"),
            format!("{output} {{ {} }}", values.join(", ")),
        ])));
    }

    fn bound_callback(&mut self, index: usize, args: &'tcx [Expr<'tcx>]) -> Code {
        let callback = &self.program.functions[&self.key].params[index].0;
        let operands = args.iter().map(|arg| self.expr(arg)).collect::<Result<Vec<_>, _>>()?;
        Ok(format!("{callback}({})", operands.join(", ")))
    }

    // Extending an ordered map is exactly ordered insertion of every item
    // in iteration order. As with FromIterator, the generic input is consumed
    // through its own IntoIterator state so custom iteration effects and
    // duplicate replacement stay observable.
    fn ordered_map_consume(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: Option<&'tcx Expr<'tcx>>,
        input: &'tcx Expr<'tcx>,
    ) -> Code {
        let (map, operation) = match receiver {
            Some(place) => (self.check.expr_ty(place).peel_refs(), "extend"),
            None => (self.check.expr_ty(e), "from_iter"),
        };
        let Some((key, value)) = self.program.types.tree_map_parts(map) else {
            return Err(format!("ordered map {operation} target"));
        };
        let source_ty = self.check.expr_ty(input);
        let into_trait = self
            .tcx
            .get_diagnostic_item(sym::IntoIterator)
            .ok_or("IntoIterator")?;
        let item_assoc = self
            .tcx
            .associated_items(into_trait)
            .in_definition_order()
            .find(|item| item.name().as_str() == "Item")
            .map(|item| item.def_id)
            .ok_or("IntoIterator::Item")?;
        let projection = Ty::new_projection(
            self.tcx,
            ty::IsRigid::No,
            item_assoc,
            self.tcx.mk_args(&[source_ty.into()]),
        );
        let element = self
            .tcx
            .try_normalize_erasing_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id),
                ty::Unnormalized::new_wip(projection),
            )
            .map_err(|_| "unresolved ordered map iterator item")?;
        if !self.ordered_map_item(key, value, element) {
            return Err(format!("ordered map {operation} item"));
        }
        let mut setup = Vec::new();
        let n = e.hir_id.local_id.as_u32();
        let place = match receiver {
            Some(receiver) => self.exclusive_place(receiver, &mut setup)?
                .ok_or("ordered map extend receiver")?,
            None => self.unique_local(format!("baFromIterMap{n}")),
        };
        let Some(next_call) = self.opaque_iterator_source(input, source_ty, &mut setup)? else {
            return Err(format!("ordered map {operation} source"));
        };
        if receiver.is_none() {
            setup.push(format!("let {place}: {} = []", self.ty(map)?));
        }
        let item = self.unique_local(format!("baMapItem{n}"));
        let step = self.ordered_map_insert_step(key, value, &place, &item, n)?;
        setup.push(format!(
            "while true {}",
            block(&[format!(
                "match {next_call} {{ .Some({item}) => {step}, .None => break }}"
            )])
        ));
        setup.push(if receiver.is_some() { "()".into() } else { place });
        Ok(block(&setup))
    }

    // String and Vec have standard Deref implementations to str and [T].
    // Other coercions can invoke user code or expose mutable state.
    fn closure_snapshot_argument(&self, raw: Ty<'tcx>, adjusted: Ty<'tcx>) -> bool {
        let ty::Ref(_, source, hir::Mutability::Not) = *raw.kind() else {
            return false;
        };
        let ty::Ref(_, target, hir::Mutability::Not) = *adjusted.kind() else {
            return false;
        };
        let ty::Adt(def, args) = source.kind() else {
            return false;
        };
        match target.kind() {
            ty::Str => self.tcx.is_lang_item(def.did(), LangItem::String),
            ty::Slice(element) => {
                self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && args.type_at(0) == *element
                    && self.program.types.snapshot_cloneable_data(target)
                    && !self.program.types.handwritten_clone_data(target)
            }
            _ => false,
        }
    }

    // `bytemuck::cast_slice::<u8, u8>` is the identity view. Keep the
    // typed receiver evaluation, but do not copy it: the Rust result remains
    // tied to the same immutable input storage. Other element widths need a
    // type-punned byte view, which Blood cannot represent as a borrowed slice.
    fn pod_slice_byte_cast(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        fn_args: ty::GenericArgsRef<'tcx>,
        value: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if id.is_local()
            || tcx.def_path_str(id) != "bytemuck::cast_slice"
            || !verified_definition(
                tcx,
                id,
                "BA_VERIFIED_BYTEMUCK",
                "md5=d94d2a070fc71fa9aaa4de4c7c0b9c36",
                "sha256=d4256f4efdfaf8ef19dbcef82777e740dcb9f3b78d44c3836fec611b26294cce",
            )
        {
            return Ok(None);
        }
        let sig = tcx
            .fn_sig(id)
            .instantiate(tcx, fn_args)
            .skip_normalization()
            .skip_binder();
        let [input] = sig.inputs() else {
            return Err("pod byte cast input".into());
        };
        let ty::Ref(_, input_slice, hir::Mutability::Not) = *input.kind() else {
            return Err("pod byte cast input".into());
        };
        let ty::Ref(_, output_slice, hir::Mutability::Not) = *sig.output().kind() else {
            return Err("pod byte cast output".into());
        };
        let ty::Slice(element) = *input_slice.kind() else {
            return Err("pod byte cast input".into());
        };
        let ty::Slice(output_element) = *output_slice.kind() else {
            return Err("pod byte cast output".into());
        };
        let byte = |ty: Ty<'tcx>| matches!(ty.kind(), ty::Uint(ty::UintTy::U8));
        if !byte(element)
            || !byte(output_element)
            || self.check.expr_ty(e).peel_refs() != output_slice
        {
            return Err("unsupported pod byte cast".into());
        }
        let source = self.unique_local(format!("baPodBytesSrc{}", e.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {source}: {} = {}", self.ty(input_slice)?, self.expr(value)?),
            source,
        ])))
    }

    pub(super) fn call(
        &mut self,
        e: &'tcx Expr<'tcx>,
        fun: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if let Some(read) = &self.program.functions[&self.key].indexed_read
            && let Some(op) = &read.operation
            && op.site == e.hir_id
        {
            return self.indexed_read(op, self.check.expr_ty(e));
        }
        if let [callback] = args
            && matches!(callback.kind, E::Closure(_))
        {
            if let Some(code) = self.thread_adapter(fun, callback)? {
                return Ok(code);
            }
            if let Some(code) = self.deferred_call(e, fun, callback)? {
                return Ok(code);
            }
        }
        if let Some(&index) = self.program.functions[&self.key].virtual_calls.get(&e.hir_id) {
            return self.bound_callback(index, args);
        }
        // The zero-key SipHash constructor: keys are fixed, so the support
        // constructor is exact and deterministic.
        if let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
            && args.is_empty()
            && self.tcx.item_name(callee).as_str() == "new"
            && self
                .tcx
                .impl_of_assoc(callee)
                .is_some_and(|imp| {
                    // Only the inherent constructor: a trait impl can define
                    // its own `new` on the type with arbitrary semantics.
                    self.tcx.trait_of_assoc(callee).is_none()
                        && self
                            .tcx
                            .type_of(imp)
                            .skip_binder()
                            .ty_adt_def()
                            .is_some_and(|adt| {
                                self.tcx.crate_name(adt.did().krate).as_str() == "std"
                                    && self.tcx.item_name(adt.did()).as_str() == "DefaultHasher"
                            })
                })
        {
            self.helper("baSipNew");
            return Ok("baSipNew()".into());
        }
        let function = &self.program.functions[&self.key];
        if let Some(op) = &function.shared_operation
            && op.call == e.hir_id
        {
            let input = self.direct_value(&args[0])?;
            let object = &function.params[1].0;
            return Ok(format!("{}.invoke({input}, {object})", op.name));
        }
        if let E::Path(ref path) = fun.kind
            && let Res::Local(key) = self.check.qpath_res(path, fun.hir_id)
            && self.local_fn_closures.contains(&key)
        {
            let mut lines = Vec::new();
            let mut names = Vec::new();
            for (index, arg) in args.iter().enumerate() {
                let ty = self.check.expr_ty_adjusted(arg);
                let name =
                    self.unique_local(format!("baFnArg{}_{index}", e.hir_id.local_id.as_u32()));
                lines.push(format!("let {name}: {} = {}", self.ty(ty)?, self.expr(arg)?));
                names.push(name);
            }
            let callee = self.expr(fun)?;
            lines.push(format!("{callee}({})", names.join(", ")));
            return Ok(block(&lines));
        }
        if let E::Path(ref path) = fun.kind
            && let Res::Local(key) = self.check.qpath_res(path, fun.hir_id)
            && let Some(&closure) = self.local_closures.get(&key)
        {
            let mut lines = Vec::new();
            let mut names = Vec::new();
            for (index, arg) in args.iter().enumerate() {
                let ty = self.check.expr_ty_adjusted(arg);
                let raw = self.check.expr_ty(arg);
                let scalar = (ty.is_primitive() || self.program.types.is_copy(ty)) && ty == raw;
                let snapshot = !scalar && self.closure_snapshot_argument(raw, ty);
                if !scalar && !snapshot {
                    return Err("non-scalar closure argument".into());
                }
                // A Copy reference can still write through to its owner. The
                // temporary below would redirect those writes to a copy.
                if self.has_interior_borrow(ty) {
                    return Err("local closure argument with interior borrow".into());
                }
                let name =
                    self.unique_local(format!("baArg{}_{index}", e.hir_id.local_id.as_u32()));
                let value = self.expr(arg)?;
                let value = if snapshot {
                    format!("({value}).clone()")
                } else {
                    value
                };
                lines.push(format!("let {name}: {} = {value}", self.ty(ty)?));
                names.push(name);
            }
            let names = names.iter().map(String::as_str).collect::<Vec<_>>();
            let body = if result_parts(self.tcx, self.check.expr_ty(e)).is_some()
                && let E::Closure(local) = closure.kind
            {
                // A direct local call produces a Result value, even if a
                // payload constructor called a function on the fail channel.
                let body = self.tcx.hir_body(local.body);
                if !self.tcx.closure_captures(local.def_id).is_empty()
                    || Self::closure_uses_try(body.value)
                    || self.program.types.borrowed(self.check.expr_ty(e))
                    || body.params.len() != names.len()
                    || body.params.iter().any(|param| {
                        !self.program.types.snapshot_cloneable_data(self.check.pat_ty(param.pat))
                    })
                {
                    return Err("unsupported local Result closure".into());
                }
                let bindings = body.params.iter().zip(names).map(|(param, name)| (param.pat, name));
                let value = self.inline_closure_body(local, bindings, &mut lines)?;
                self.std_results.insert(e.hir_id);
                value
            } else {
                self.closure(closure, &names, &mut lines)?
            };
            lines.push(body);
            return Ok(block(&lines));
        }
        let explicit_deref_path = self.deref_callback(fun);
        if let ty::Param(param) = self.check.raw.expr_ty(fun).peel_refs().kind()
            && (matches!(fun.kind, E::Path(_)) || explicit_deref_path.is_some())
            && self.program.functions[&self.key]
                .callables
                .contains_key(&param.index)
        {
            let moves = self.program.functions[&self.key].callables[&param.index]
                .moves
                .clone();
            let args = args
                .iter()
                .enumerate()
                .map(|(index, arg)| {
                    self.expr(arg).map(|arg| {
                        if self.component_ops.is_some() || moves.get(index) == Some(&true) {
                            format!("move {arg}")
                        } else {
                            arg
                        }
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
            let callee = explicit_deref_path.unwrap_or(fun);
            // Function values cannot declare a fail channel. Mark this call
            // even when evaluating an argument recorded a fallible invocation.
            if result_parts(self.tcx, self.check.expr_ty(e)).is_some() {
                self.std_results.insert(e.hir_id);
            }
            return Ok(format!("{}({})", self.expr(callee)?, args.join(", ")));
        }
        // A fixed mutable binding to a callback parameter names the same
        // slot as the BaFnMut witness receiver. Fallible callbacks use the
        // value-returning witness too; the concrete function pointer
        // specialization uses the same std.Result value ABI.
        if self.fixed_local(fun)
            && let ty::Ref(_, inner, hir::Mutability::Mut) = self.check.expr_ty(fun).kind()
        {
            match inner.kind() {
                ty::Param(_) => return self.stored_callback(e, fun, args),
                ty::FnPtr(..)
                    if result_parts(self.tcx, self.check.expr_ty(e)).is_some()
                        && !self.program.types.borrowed(self.check.expr_ty(e))
                        && args.iter().all(|arg| {
                            let ty = self.check.expr_ty(arg);
                            ty == self.check.expr_ty_adjusted(arg)
                                && !ty.is_ref()
                                && self.program.types.is_copy(ty)
                        }) =>
                {
                    return self.fn_pointer_call(e, fun, args);
                }
                _ => {}
            }
        }
        // A constructor can invoke a callback before moving it into its
        // result. This parameter still has the owner's generic type F.
        // Inlined iterator closures have a verified capture slot for FnMut.
        // Fallible FnMut parameters are passed as stateful witnesses, so
        // successive invocations must borrow the same parameter slot.
        if matches!(self.check.expr_ty(fun).kind(), ty::Param(_))
            && matches!(fun.kind, E::Path(_))
            && let Some(kind) = self.check
                .type_dependent_def_id(e.hir_id)
                .and_then(|method| self.tcx.trait_of_assoc(method))
                .and_then(|owner| self.tcx.fn_trait_kind_from_def_id(owner))
            && (kind == ty::ClosureKind::Fn
                || (kind == ty::ClosureKind::FnMut && self.in_closure && self.closure_output.is_none())
                || (kind == ty::ClosureKind::FnMut
                    && result_parts(self.tcx, self.check.expr_ty(e)).is_some()
                    && self.expr_local(fun).is_some_and(|key| {
                        matches!(self.tcx.parent_hir_node(key), hir::Node::Param(_))
                    })))
        {
            return self.stored_callback(e, fun, args);
        }
        if matches!(self.check.expr_ty(fun).kind(), ty::FnPtr(..)) {
            return self.fn_pointer_call(e, fun, args);
        }
        let ty::FnDef(id, generic_args) = *self.check.expr_ty(fun).kind() else {
            return Err("indirect call".into());
        };
        let tcx = self.tcx;
        if args.is_empty() && matches!(fun.kind, E::Path(_)) && atomic::spin_hint(tcx, id) {
            // A processor hint carries no Rust memory or scheduling effects.
            return Ok("()".into());
        }
        // The out-parameter proof excludes reads, aliasing and indirect uses.
        if tcx.is_diagnostic_item(rustc_span::Symbol::intern("ptr_write"), id)
            && let [dest, value] = args
            && let E::Path(path) = dest.kind
            && let Res::Local(local) = self.check.qpath_res(&path, dest.hir_id)
            && let Some(&index) = self.origins.get(&local)
            && self
                .program
                .types
                .unsafe_outparams
                .get(&self.id)
                .is_some_and(|indexes| self.key.args.is_none() && indexes.contains(&index))
            && let Some(place) = self.bindings.get(&local).cloned()
        {
            let value = self.expr(value)?;
            return Ok(block(&[format!("{place} = {value}"), "()".into()]));
        }
        // ub_checks is a compilation-time intrinsic. Its value must be the
        // value of this rustc session because user code can observe it.
        if tcx.is_intrinsic(id, sym::ub_checks) && args.is_empty() {
            return Ok(rustc_middle::mir::RuntimeChecks::UbChecks.value(tcx.sess).to_string());
        }
        if tcx.is_intrinsic(id, sym::discriminant_value) && args.len() == 1 {
            return self.enum_discriminant(&args[0]);
        }
        if args.len() == 1 && crate::program::from_iterator_method(tcx, id) {
            let output = self.check.expr_ty(e);
            if self.program.types.tree_map(output) {
                return self.ordered_map_consume(e, None, &args[0]);
            }
            if let Some(iterator) = crate::program::vec_from_iterator(
                tcx, self.id, self.check.raw.expr_ty(&args[0]), self.check.raw.expr_ty(e),
            ) {
                // The blanket IntoIterator impl returns I itself. Vec may query
                // size_hint repeatedly while growing, so require its inert default.
                let hint = tcx.associated_items(iterator).in_definition_order()
                    .find(|item| item.name().as_str() == "size_hint")
                    .ok_or("Iterator::size_hint")?;
                let actual = self.check.expr_ty(&args[0]);
                if let ty::Param(p) = actual.kind() {
                    self.default_reductions.insert((hint.def_id, p.index));
                } else {
                    let env = ty::TypingEnv::post_analysis(tcx, self.id);
                    if actual.has_non_region_param()
                        || super::traits::iterator_method_overridden(tcx, env, hint.def_id, actual)
                    {
                        return Err("unproven FromIterator size hint".into());
                    }
                    self.concrete_witnesses.push((iterator, actual));
                }
                let next = tcx.lang_items().get(LangItem::IteratorNext).ok_or("Iterator::next")?;
                let witness = self.iterator_next_witness(iterator, next);
                let cursor = self.unique_local("baFromIter".into());
                let values = self.unique_local("baCollected".into());
                let item = self.unique_local("baElement".into());
                let source = self.expr(&args[0])?;
                let transfer = if self.program.types.is_copy(actual) { "" } else { "move " };
                let ty = self.ty(output)?;
                return Ok(block(&[
                    format!("let {cursor} = {transfer}{source}"),
                    format!("let {values}: {ty} = []"),
                    Self::opaque_loop(
                        &format!("move {witness}.next(mut {cursor})"),
                        &item,
                        &[format!("{values}.push(move {item})")],
                    ),
                    format!("move {values}"),
                ]));
            }
        }
        // A direct import is identified by its linker symbol, C calling
        // convention and entire signature. A local Rust function with the
        // same spelling, or an alias of another symbol, is unrelated.
        if matches!(fun.kind, E::Path(_)) && tcx.is_foreign_item(id) {
            let attrs = tcx.codegen_fn_attrs(id);
            let symbol = attrs.symbol_name.unwrap_or_else(|| tcx.item_name(id));
            let sig = tcx.fn_sig(id).instantiate_identity().skip_binder();
            let output = sig.output();
            if attrs.link_ordinal.is_none()
                && sig.abi() == (rustc_abi::ExternAbi::C { unwind: false })
                && !sig.c_variadic()
                && sig.inputs().len() == args.len()
                && sig.inputs().iter().all(|&arg| arg == output)
                && crate::program::libm_symbol(symbol.as_str(), output, args.len())
            {
                let operands = args.iter().map(|arg| self.expr(arg)).collect::<Result<Vec<_>, _>>()?;
                self.effects.needs.insert("BaFfi".into());
                return Ok(format!("BaFfi.{symbol}({})", operands.join(", ")));
            }
        }
        if let Some([left, right]) = self.program.types.rc_ptr_eq(self.check.raw, e) {
            return Ok(format!(
                "({}.token == {}.token)",
                self.rc_identity_token(left)?,
                self.rc_identity_token(right)?
            ));
        }
        if let [value] = args
            && matches!(fun.kind, E::Path(_))
            && let Some(code) = self.num_cast(e, id, generic_args.skip_binder(), value)
        {
            return code;
        }
        if let [value] = args
            && matches!(fun.kind, E::Path(_))
            && let Some(code) = self.pod_slice_byte_cast(e, id, generic_args.skip_binder(), value)?
        {
            return Ok(code);
        }
        if let [receiver, index] = args
            && let Some(code) = self.vec_index_edit(e, id, receiver, index)?
        {
            return Ok(code);
        }
        if let Some(code) = self.iterator_identity_constructor(e, id, args)? {
            return Ok(code);
        }
        if matches!(fun.kind, E::Path(_))
            && let [callback] = args
            && tcx.item_name(id).as_str() == "from_fn"
            && tcx.crate_name(id.krate).as_str() == "core"
            && matches!(tcx.def_path_str(id).as_str(), "core::array::from_fn" | "std::array::from_fn")
            && matches!(callback.kind, E::Closure(_) | E::Path(_))
        {
            return self.array_map(e, None, tcx.types.usize, callback);
        }
        if matches!(fun.kind, E::Path(_))
            && let [value] = args
            && tcx.item_name(id).as_str() == "from_u32"
            && self.inherent_char_method(id)
        {
            self.helper("baCharFromU32");
            return Ok(format!("baCharFromU32({})", self.expr(value)?));
        }
        if let [receiver] = args
            && matches!(
                tcx.item_name(id).as_str(),
                "as_deref" | "unwrap_or_default" | "flatten"
            )
            && self.is_option_method(id)
        {
            return self.option_projection(e, receiver, tcx.item_name(id).as_str());
        }
        if let [receiver, other] = args
            && matches!(tcx.item_name(id).as_str(), "and" | "zip")
            && self.is_option_method(id)
        {
            return self.option_pair(e, receiver, other, tcx.item_name(id).as_str());
        }
        // `f64::midpoint(a, b)` is the static spelling of the inherent
        // method: same definition, same bits.
        if tcx.item_name(id).as_str() == "midpoint"
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
            && let [first, second] = args
        {
            let ty = self.check.expr_ty(first);
            if ty.is_floating_point() {
                return self.float_midpoint(e, ty, first, second);
            }
        }
        if matches!(fun.kind, E::Path(_))
            && let [receiver, rest @ ..] = args
            && let Some(value) = self.ascii_sequence(id, receiver, rest)?
        {
            return Ok(value);
        }
        if matches!(fun.kind, E::Path(_))
            && let [receiver, rest @ ..] = args
            && let Some(value) = self.replace_text(id, receiver, rest)?
        {
            return Ok(value);
        }
        if matches!(fun.kind, E::Path(_))
            && let [receiver, rest @ ..] = args
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_str())
            && let Some(value) = self.text_matches(tcx.item_name(id).as_str(), receiver, rest)?
        {
            return Ok(value);
        }
        if let [iter] = args
            && matches!(fun.kind, E::Path(_))
            && matches!(tcx.item_name(id).as_str(), "collect" | "count")
            && let Some(value) = self.split_terminal(e, id, iter, &[])?
        {
            return Ok(value);
        }
        if let [iter] = args
            && matches!(fun.kind, E::Path(_))
            && tcx.item_name(id).as_str() == "collect"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Iterator))
        {
            let (target, _) = self.resolved(id, generic_args.skip_binder());
            if target != id {
                return Err("overridden iterator collect".into());
            }
            return self.reduce(e, iter, "collect", &[]);
        }
        // Hash container constructors lower to the native Blood ones. The
        // Default::default() on a hash container is the empty map/set: the
        // standard impl is structural, and no user impl can exist for a
        // standard type.
        if tcx.is_diagnostic_item(sym::default_fn, id) {
            let out = self.check.expr_ty(e);
            if self.program.types.hash_map(out) || self.program.types.hash_set(out) {
                self.ty(out)?;
                let container = if self.program.types.hash_map(out) {
                    "Map"
                } else {
                    "Set"
                };
                return Ok(format!("{container}.new()"));
            }
        }
        // hasher is never spelled out in a new/with_capacity call, so the
        // receiver type alone decides.
        if tcx.crate_name(id.krate).as_str() == "std"
            && matches!(tcx.item_name(id).as_str(), "new" | "with_capacity")
            && args.len() == usize::from(tcx.item_name(id).as_str() == "with_capacity")
        {
            let out = self.check.expr_ty(e);
            if self.program.types.hash_map(out) || self.program.types.hash_set(out) {
                self.ty(out)?;
                let container = if self.program.types.hash_map(out) {
                    "Map"
                } else {
                    "Set"
                };
                if tcx.item_name(id).as_str() == "new" {
                    return Ok(format!("{container}.new()"));
                }
                let capacity = self.expr(&args[0])?;
                return Ok(format!("{container}.with_capacity({capacity})"));
            }
        }
        // Preserve the observable Cow variant, including valid input that
        // already contains a literal replacement character.
        if !id.is_local()
            && tcx.def_kind(id) == DefKind::AssocFn
            && matches!(tcx.item_name(id).as_str(), "from_utf8_lossy" | "from_utf16_lossy")
            && tcx.trait_of_assoc(id).is_none()
            && let Some(owner) = tcx.impl_of_assoc(id)
            && tcx.type_of(owner).skip_binder().ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
            && let [units] = args
        {
            let helper = if tcx.item_name(id).as_str() == "from_utf16_lossy" {
                "baLossyUtf16"
            } else if crate::types::cow_str(tcx, self.check.expr_ty(e)) {
                self.ty(self.check.expr_ty(e))?;
                "baLossyText"
            } else {
                return Err("unsupported lossy text output".into());
            };
            let source = self.check.expr_ty(units).peel_refs();
            let value = self.expr(units)?;
            let slice = match source.kind() {
                ty::Slice(_) => value,
                ty::Array(..) => format!("({value})[..]"),
                ty::Adt(def, _) if tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    format!("({value})[..]")
                }
                _ => return Err("custom Unicode source".into()),
            };
            self.helper(helper);
            return Ok(format!("{helper}({slice})"));
        }
        // io::Error constructors build the structural pair directly. The
        // Display text of a custom error is exactly its payload's text, so
        // string payloads are exact; other error payloads stay TODO until
        // their own Display is translated.
        if !id.is_local() {
            let id = if tcx.trait_of_assoc(id).is_some() {
                self.resolved(id, generic_args.skip_binder()).0
            } else {
                id
            };
            let sig_output = tcx
                .fn_sig(id)
                .skip_binder()
                .output()
                .skip_binder()
                .peel_refs();
            let cow_output = tcx
                .impl_of_assoc(id)
                .map(|imp| tcx.type_of(imp).skip_binder().peel_refs())
                .filter(|self_ty| {
                    crate::types::cow_str(tcx, *self_ty)
                        || crate::types::cow_byte_slice(tcx, *self_ty)
                })
                .unwrap_or(sig_output);
            if tcx.item_name(id).as_str() == "from"
                && args.len() == 1
                && tcx.def_kind(id) == crate::hir::def::DefKind::AssocFn
                && crate::types::cow_str(tcx, cow_output)
            {
                let arg_ty = self.check.expr_ty(&args[0]).peel_refs();
                let variant = if arg_ty.is_str() {
                    "Borrowed"
                } else if arg_ty
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
                {
                    "Owned"
                } else {
                    return Err("cow conversion source".into());
                };
                let value = self.expr(&args[0])?;
                return Ok(format!(
                    "BaCowStr.{variant} {{ field0: ({value}).clone() }}"
                ));
            }
            if tcx.item_name(id).as_str() == "from"
                && args.len() == 1
                && tcx.def_kind(id) == crate::hir::def::DefKind::AssocFn
                && crate::types::cow_byte_slice(tcx, cow_output)
            {
                let arg_ty = self.check.expr_ty(&args[0]);
                let variant = if arg_ty.is_ref() { "Borrowed" } else { "Owned" };
                let value = self.expr(&args[0])?;
                return Ok(format!(
                    "BaCowBytes.{variant} {{ field0: ({value}).clone() }}"
                ));
            }
        }
        if !id.is_local() {
            if args.is_empty()
                && tcx.def_kind(id) == DefKind::AssocFn
                && tcx.item_name(id).as_str() == "new"
                && tcx.trait_of_assoc(id).is_none()
                && let Some(owner) = tcx.impl_of_assoc(id)
                && let Some(def) = tcx.type_of(owner).skip_binder().ty_adt_def()
                && crate::types::is_std_path_buf(tcx, def.did())
                && self.check.expr_ty(e).ty_adt_def() == Some(def)
            {
                let dest = self.ty(self.check.expr_ty(e))?;
                return Ok(format!("{dest} {{ encoded: [] }}"));
            }
            if tcx.def_kind(id) == DefKind::Fn
                && tcx.crate_name(id.krate).as_str() == "std"
                && tcx.def_path_str(tcx.parent(id)) == "std::fs"
            {
                match (tcx.item_name(id).as_str(), args) {
                    ("read" | "read_to_string" | "create_dir" | "create_dir_all" | "remove_file" | "remove_dir", [path]) => {
                        return self.filesystem_call(e, id, path, None);
                    }
                    ("write" | "rename" | "copy", [path, data]) => return self.filesystem_call(e, id, path, Some(data)),
                    _ => {}
                }
            }
            if tcx.def_kind(id) == DefKind::AssocFn
                && tcx.item_name(id).as_str() == "replace_range"
                && tcx.trait_of_assoc(id).is_none()
                && let Some(imp) = tcx.impl_of_assoc(id)
                && let Some(owner) = tcx.type_of(imp).skip_binder().ty_adt_def()
                && tcx.is_lang_item(owner.did(), LangItem::String)
                && let [receiver, rest @ ..] = args
                && self.check.expr_ty(receiver).peel_refs().ty_adt_def() == Some(owner)
            {
                return self.edit_string(receiver, "replace_range", rest);
            }
            let io_impl = tcx.def_kind(id) == crate::hir::def::DefKind::AssocFn
                && tcx
                    .fn_sig(id)
                    .skip_binder()
                    .output()
                    .skip_binder()
                    .ty_adt_def()
                    .is_some_and(|def| crate::types::is_io_error(tcx, def.did()))
                && matches!(tcx.crate_name(id.krate).as_str(), "std" | "core" | "alloc");
            if io_impl
                && tcx.item_name(id).as_str() == "new"
                && let [kind, message] = args
            {
                let message_ty = self.check.expr_ty(message).peel_refs();
                if !message_ty.is_str()
                    && !message_ty
                        .ty_adt_def()
                        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
                {
                    return Err("non-text io error payload".into());
                }
                let kind = self.expr(kind)?;
                let message = self.expr(message)?;
                return Ok(format!(
                    "BaIoError {{ kind: {kind}, message: ({message}).clone() }}"
                ));
            }
            if io_impl
                && tcx.item_name(id).as_str() == "other"
                && let [message] = args
            {
                let message_ty = self.check.expr_ty(message).peel_refs();
                if !message_ty.is_str()
                    && !message_ty
                        .ty_adt_def()
                        .is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String))
                {
                    return Err("non-text io error payload".into());
                }
                let message = self.expr(message)?;
                return Ok(format!(
                    "BaIoError {{ kind: BaIoErrorKind.Other, message: ({message}).clone() }}"
                ));
            }
            // From<ErrorKind> for io::Error: the Display text is the kind's
            // pinned description.
            if io_impl
                && tcx.item_name(id).as_str() == "from"
                && let [kind] = args
                && crate::types::is_io_error_kind(
                    tcx,
                    self.check
                        .expr_ty(kind)
                        .ty_adt_def()
                        .map(|d| d.did())
                        .unwrap_or(id),
                )
            {
                let code = self.expr(kind)?;
                return Ok(self.io_error_from_kind(kind, &code));
            }
        }
        if matches!(
            tcx.def_path_str(id).as_str(),
            "std::num::NonZero::<T>::new" | "core::num::NonZero::<T>::new"
        ) && let [value] = args
        {
            let inner = self.check.expr_ty(value);
            if !inner.is_primitive() || self.check.expr_ty(value) != inner {
                return Err("non-scalar NonZero input".into());
            }
            let output = self.ty(self.check.expr_ty(e))?;
            let zero = if inner.is_floating_point() {
                "0.0".into()
            } else {
                format!("0{}", self.ty(inner)?)
            };
            let input = self.unique_local(format!("baNonZero{}", e.hir_id.local_id.as_u32()));
            let input_ty = self.ty(inner)?;
            let value = self.expr(value)?;
            return Ok(format!(
                "{{ let {input}: {input_ty} = {value}\nif {input} == {zero} {{ {output}.None }} else {{ {output}.Some({input}) }} }}"
            ));
        }
        // Formatter writes can also reach here as plain calls when a derive
        // or macro refers to the method by path.
        if tcx.def_path_str(id).contains("fmt::Formatter")
            && let Some(buf) = self.fmt_buffer()
            && let [receiver, rest @ ..] = args
            && self.fmt_param_use(receiver)
        {
            match tcx.item_name(id).as_str() {
                "write_str" if let [piece] = rest => {
                    let piece = self.expr(piece)?;
                    return Ok(format!("{{ {buf}.push({piece}) }}"));
                }
                "write_char" if let [c] = rest => {
                    let c = self.expr(c)?;
                    return Ok(format!(
                        "{{ std.text.push_char(mut {buf}, std.text.Char({c})) }}"
                    ));
                }
                "write_fmt" if let [template] = rest => {
                    let Some((tokens, ctors, values)) = self.fmt_parse_write(template) else {
                        return Err("fmt write shape".into());
                    };
                    let mut lines = Vec::new();
                    self.fmt_emit(&buf, &tokens, ctors, values, &mut lines)?;
                    return Ok(block(&lines));
                }
                // Long records lower to one call carrying the field names
                // and values as arrays: debug_struct_fields_finish(f,
                // "Name", &["a", ..], &[&self.a, ..]).
                n if (n == "debug_struct_fields_finish" || n == "debug_tuple_fields_finish")
                    && let [type_name, names, values] = rest =>
                {
                    let type_name = match type_name.kind {
                        E::Lit(lit) if let LitKind::Str(sym, ..) = lit.node => {
                            sym.as_str().to_string()
                        }
                        _ => return Err("fmt debug type name".into()),
                    };
                    let resolve_array = |mut x: &'tcx Expr<'tcx>| -> &'tcx Expr<'tcx> {
                        loop {
                            match x.kind {
                                E::AddrOf(_, _, next) => x = next,
                                E::Path(ref path) => {
                                    if let Res::Local(id) = self.check.qpath_res(path, x.hir_id)
                                        && let Some(init) = self.fmt_lets.get(&id)
                                    {
                                        x = init;
                                        continue;
                                    }
                                    return x;
                                }
                                _ => return x,
                            }
                        }
                    };
                    let inner_names = resolve_array(names);
                    let inner_values = resolve_array(values);
                    let (E::Array(name_exprs), E::Array(value_exprs)) =
                        (inner_names.kind, inner_values.kind)
                    else {
                        return Err("fmt debug fields shape".into());
                    };
                    if name_exprs.len() != value_exprs.len() {
                        return Err("fmt debug fields len".into());
                    }
                    let tuple = n == "debug_tuple_fields_finish";
                    let mut fields: Vec<(Option<String>, &'tcx Expr<'tcx>)> = Vec::new();
                    for (name_expr, value_expr) in name_exprs.iter().zip(value_exprs.iter()) {
                        let field_name = match name_expr.kind {
                            E::Lit(lit) if let LitKind::Str(sym, ..) = lit.node => {
                                sym.as_str().to_string()
                            }
                            _ => return Err("fmt debug field name".into()),
                        };
                        fields.push((if tuple { None } else { Some(field_name) }, value_expr));
                    }
                    let mut lines = Vec::new();
                    self.fmt_debug_record(&buf, &type_name, tuple, &fields, &mut lines)?;
                    return Ok(block(&lines));
                }
                _ => (),
            }
        }
        if let Some(buf) = self.fmt_buffer()
            && let [receiver, formatter] = args
            && self.fmt_param_use(formatter)
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| crate::program::lower_hex_trait(tcx, tr))
            && tcx.item_name(id).as_str() == "fmt"
        {
            let ty = self.check.expr_ty_adjusted(receiver).peel_refs();
            if ty.is_integral() && self.check.expr_ty(receiver).peel_refs() == ty {
                return self.push_integer_hex(&buf, ty, receiver);
            }
            let (target, types) = self.resolved(id, generic_args.skip_binder());
            if target.is_local() {
                let key = self.call_key(target, types)?;
                let text =
                    self.invoke_instantiated(key, &[receiver], None, Some(types), None, None)?;
                return Ok(format!("{{ {buf}.push({text}) }}"));
            }
            let caller = &self.program.functions[&self.key];
            if caller.fmt_lower_hex
                && generic_args.skip_binder().type_at(0)
                    == normalized_signature(tcx, self.key)?.inputs()[0].peel_refs()
            {
                let witness = &caller.params[1].0;
                let value = self.expr(receiver)?;
                return Ok(format!("{{ {buf}.push({witness}({value})) }}"));
            }
        }
        // UFCS forwards `fmt::Display::fmt(&x, f)` arrive as plain calls:
        // the inner text lands in the same append-only buffer.
        if self.fmt_buffer().is_some()
            && tcx.item_name(id).as_str() == "fmt"
            && let [receiver, formatter] = args
            && self.fmt_param_use(formatter)
            && tcx.trait_of_assoc(id).is_some_and(|tr| {
                tcx.is_diagnostic_item(sym::Display, tr) || tcx.is_diagnostic_item(sym::Debug, tr)
            })
        {
            let buf = self.fmt_buffer().unwrap();
            let recv_ty = self.check.expr_ty_adjusted(receiver).peel_refs();
            let numeric = matches!(recv_ty.kind(), ty::Uint(..) | ty::Int(..))
                && !matches!(
                    recv_ty.kind(),
                    ty::Uint(rustc_middle::ty::UintTy::U128)
                        | ty::Int(rustc_middle::ty::IntTy::I128)
                );
            let is_text = recv_ty.is_str()
                || matches!(recv_ty.kind(), ty::Adt(def, _) if tcx.is_lang_item(def.did(), crate::LangItem::String))
                || matches!(recv_ty.kind(), ty::Bool | ty::Char);
            // Primitives and text write their plain text: exact whenever
            // the hole carries no spec, because a forward is not a write
            // use and any spec use of the outer type stays TODO.
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let targs = tcx.mk_args(&[recv_ty.into()]);
            let instance = ty::Instance::try_resolve(tcx, env, id, targs)
                .ok()
                .flatten()
                .ok_or("fmt forward resolve")?;
            let target = instance.def_id();
            let types = instance.args;
            if target.is_local() && !numeric && !is_text {
                let write = self.invoke(self.call_key(target, types)?, &[receiver], None)?;
                return Ok(format!("{{ {buf}.push({write}) }}"));
            }
            if tcx.trait_of_assoc(id).is_some_and(|tr| tcx.is_diagnostic_item(sym::Debug, tr)) {
                return self.fmt_debug_forward(&buf, receiver);
            }
            let value = self.expr(receiver)?;
            if numeric {
                let conv = self.fmt_int_conv(recv_ty, value)?;
                let push = if matches!(recv_ty.kind(), ty::Int(..)) {
                    "push_i64"
                } else {
                    "push_u64"
                };
                return Ok(format!("{{ std.text.{push}(mut {buf}, {conv}) }}"));
            }
            if matches!(recv_ty.kind(), ty::Bool) {
                return Ok(format!(
                    "{{ if {value} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }} }}"
                ));
            }
            if matches!(recv_ty.kind(), ty::Char) {
                return Ok(format!(
                    "{{ std.text.push_char(mut {buf}, std.text.Char({value})) }}"
                ));
            }
            // The structural io::Error representation stores exactly the
            // text used by its Display implementation. Constructors either
            // preserve the custom payload text or use the ErrorKind
            // description, and no other operation can mutate that text.
            let display_forward = tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Display, tr));
            if display_forward
                && matches!(recv_ty.kind(), ty::Adt(def, _) if crate::types::is_io_error(tcx, def.did()))
            {
                return Ok(format!("{{ {buf}.push(({value}).message) }}"));
            }
            if is_text {
                return Ok(format!("{{ {buf}.push({value}) }}"));
            }
            if let Some(text) = self.mir_display_text(target, types, value, receiver)? {
                return Ok(format!("{{ {buf}.push({text}) }}"));
            }
            return Err("fmt forward".into());
        }
        // The derive emits the debug record helpers as plain calls with the
        // formatter as the first argument.
        if tcx.item_name(id).as_str().starts_with("debug_")
            && tcx.def_path_str(id).contains("fmt::Formatter")
            && let Some(buf) = self.fmt_buffer()
            && let [receiver, rest @ ..] = args
        {
            let mut lines = Vec::new();
            self.fmt_debug_write(&buf, tcx.item_name(id).as_str(), receiver, rest, &mut lines)?;
            return Ok(block(&lines));
        }
        // must_use is the identity function.
        if tcx.item_name(id).as_str() == "must_use"
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std")
            && let [inner] = args
        {
            return self.expr(inner);
        }
        // Rust's print macros pass the same Arguments template as format!.
        // Only buffer inert formatters: a user Display can interleave writes
        // or fail after a prefix has already reached the stream.
        let stream = if !id.is_local() && tcx.crate_name(id.krate).as_str() == "std" {
            match tcx.def_path_str(id).as_str() {
                "std::io::_print" => Some("BaStdout"),
                "std::io::_eprint" => Some("BaStderr"),
                _ => None,
            }
        } else {
            None
        };
        if (stream.is_some() || matches!(
            tcx.def_path_str(id).as_str(),
            "core::fmt::format" | "std::fmt::format"
        )) && let [template] = args
        {
            let Some((tokens, ctors, values)) = self.fmt_parse_write(template) else {
                return Err("fmt format shape".into());
            };
            if stream.is_some() && values.values.iter().enumerate().any(|(index, arg)| {
                let ty = self.check.expr_ty_adjusted(arg).peel_refs();
                if matches!(ty.kind(), ty::Float(ty::FloatTy::F32 | ty::FloatTy::F64)) {
                    return ctors.iter().zip(&values.field_by_ctor).any(|(ctor, &field)| {
                        field == index && !matches!(
                            ctor,
                            FmtCtor::Display | FmtCtor::Debug | FmtCtor::LowerExp | FmtCtor::UpperExp
                        )
                    });
                }
                !(ty.is_integral() || ty.is_bool() || ty.is_char() || ty.is_str()
                    || ty.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), crate::LangItem::String)))
            }) {
                return Err("non-scalar print formatter".into());
            }
            let buf = self.unique_local(format!("baFmtText{}", e.hir_id.local_id.as_u32()));
            let mut lines = vec!["let ".to_string() + &buf + " = \"\".clone()"];
            self.fmt_emit(&buf, &tokens, ctors, values, &mut lines)?;
            if let Some(service) = stream {
                self.program.types.witness_declarations.borrow_mut().insert(
                    service.into(),
                    format!("pub service {service} {{\n    fn write(text: str);\n}}"),
                );
                self.effects.needs.insert(service.into());
                lines.push(format!("{service}.write({buf})"));
            } else {
                lines.push(buf);
            }
            return Ok(block(&lines));
        }
        // A panic macro reaches a core::panicking call. It diverges in Rust,
        // so an assertion that can never fall through is the exact behavior:
        // reaching it crashes both sides. The trailing value is dead code
        // that only satisfies Blood typing.
        // Blood has no drop glue. Moving the argument into an unused local
        // consumes it in the same ownership discipline; custom destructors
        // are outside the representable value model.
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::mem::drop" | "std::mem::drop"
        ) && let [value] = args
        {
            let dropped = self.unique_local(format!("baDrop{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[format!("let {dropped} = {}", self.expr(value)?)]));
        }
        // mem::replace evaluates its destination before the replacement
        // value. Emit the place first, then hand both to Blood's atomic
        // replacement operation so the old value and the write stay paired.
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::mem::replace" | "std::mem::replace"
        ) && let [dest, value] = args
        {
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(dest, &mut lines)? else {
                return Err("replace of a non-place".into());
            };
            self.require_storable(self.check.expr_ty(dest))?;
            self.require_storable(self.check.expr_ty(value))?;
            if let Some(count) = self.array_view_copy_len(dest)? {
                let suffix = e.hir_id.local_id.as_u32();
                let new = self.unique_local(format!("baReplacement{suffix}"));
                let old = self.unique_local(format!("baReplaced{suffix}"));
                let ty = self.ty(self.check.expr_ty(value))?;
                let value = self.value(value)?;
                lines.push(format!("let {new}: {ty} = {value}"));
                let snapshot = self.array_view_snapshot(&place, count, dest);
                lines.push(format!("let {old}: {ty} = {snapshot}"));
                for i in 0..count {
                    lines.push(format!("{place}[{i}] = {new}[{i}]"));
                }
                lines.push(old);
                return Ok(block(&lines));
            }
            lines.push(format!(
                "std.mem.replace(mut {place}, move {})",
                self.expr(value)?
            ));
            return Ok(block(&lines));
        }
        // mem::swap on two exclusive places: exact because Rust's &mut
        // no-alias guarantee means temporaries cannot observe either write.
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::mem::swap" | "std::mem::swap"
        ) && let [left, right] = args
        {
            let mut lines = Vec::new();
            let Some(lplace) = self.exclusive_place(left, &mut lines)? else {
                return Err("swap of a non-place".into());
            };
            let Some(rplace) = self.exclusive_place(right, &mut lines)? else {
                return Err("swap of a non-place".into());
            };
            if lplace == rplace {
                return Err("swap of the same place".into());
            }
            if let Some(count) = self.array_view_copy_len(left)?.or(self.array_view_copy_len(right)?)
            {
                lines.push(format!("assert {lplace}.len() == {count}"));
                lines.push(format!("assert {rplace}.len() == {count}"));
                for i in 0..count {
                    let tmp = self.unique_local(format!("baSwap{}_{i}", e.hir_id.local_id.as_u32()));
                    lines.push(format!("let {tmp} = {lplace}[{i}]"));
                    lines.push(format!("{lplace}[{i}] = {rplace}[{i}]"));
                    lines.push(format!("{rplace}[{i}] = {tmp}"));
                }
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let swapped = self.check.expr_ty_adjusted(left).peel_refs();
            if !self.program.types.is_copy(swapped) {
                // Blood requires Storable to swap values that move.
                if (self.program.types.tree(swapped).is_some()
                    || swapped
                        .ty_adt_def()
                        .is_some_and(|def| self.program.types.binary_trees.contains_key(&def.did())))
                    && let ty::Adt(_, args) = swapped.kind()
                    && matches!(args.type_at(0).kind(), ty::Param(_))
                {
                    let storage = self.tcx.mk_args(&[args.type_at(0).into()]);
                    self.method_witnesses.push((rustc_span::Symbol::intern("std.Storable"), storage));
                } else if swapped.has_non_region_param() {
                    return Err("swap of a generic value that moves".into());
                }
                lines.push(format!("std.mem.swap(mut {lplace}, mut {rplace})"));
                return Ok(block(&lines));
            }
            let suffix = e.hir_id.local_id.as_u32();
            let tmp = self.unique_local(format!("baSwap{suffix}"));
            lines.push(format!("let {tmp} = {lplace}"));
            lines.push(format!("{lplace} = {rplace}"));
            lines.push(format!("{rplace} = {tmp}"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        // size_of is a compile-time constant for concrete types.
        if is_size_of(tcx, id) && args.is_empty() {
            let target = generic_args
                .skip_binder()
                .get(0)
                .and_then(|a| a.as_type())
                .ok_or("size_of without type")?;
            if target.has_non_region_param() {
                return self.projected_intrinsic(target, ProjectedIntrinsic::SizeOf);
            }
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let layout = tcx
                .layout_of(env.as_query_input(target))
                .map_err(|_| "size_of of a type without a known layout")?;
            let bytes = layout.size.bytes();
            return Ok(format!("{bytes}u64"));
        }
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::panicking::panic" | "std::rt::panic" | "std::rt::begin_panic"
        ) && let [message] = args
            && let E::Lit(lit) = message.kind
            && matches!(lit.node, LitKind::Str(..))
        {
            let target = self.check.expr_ty_adjusted(e);
            let trap = format!("baTrap{}", e.hir_id.local_id.as_u32());
            let mut lines = vec![
                format!("let {trap} = 0u32"),
                format!("assert ({trap} != {trap})"),
            ];
            if target.is_unit() {
                return Ok(block(&lines));
            }
            if let Some(dummy) = scalar_default(target)
                .map(str::to_string)
                .or_else(|| self.plain_default(target))
            {
                lines.push(dummy);
                return Ok(block(&lines));
            }
            // `assert false` never returns in Blood, so a diverging panic is valid
            // even where Rust's `!` is coerced to a generic or composite type
            // with no supported placeholder value.
            return Ok("assert false".into());
        }
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::panicking::panic_assert_failed" | "core::panicking::assert_failed"
        ) {
            return Ok("assert false".into());
        }
        // Both reading the argument and running Display must be inert.
        if matches!(
            tcx.def_path_str(id).as_str(),
            "core::panicking::panic_display" | "std::rt::panic_display"
        ) && let [message] = args
        {
            let mut value = message;
            while let E::AddrOf(_, _, inner) = value.kind {
                value = inner;
            }
            if !self.inert_panic_input(value)
                || !self.inert_format_data(self.check.expr_ty_adjusted(value), false)
            {
                return Err("panic display payload".into());
            }
            let name = self.unique_local(format!("baPanicDisp{}", e.hir_id.local_id.as_u32()));
            let mut lines = vec![format!(
                "let {name}: {} = {}",
                self.ty(self.check.expr_ty(value))?,
                self.expr(value)?
            )];
            lines.push("assert false".into());
            return Ok(block(&lines));
        }
        // A literal-only Arguments::from_str has no lazy inputs at all. The
        // owner type is rustc's format Arguments lang item; user functions
        // with the same name do not satisfy that identity.
        if tcx.is_lang_item(id, LangItem::PanicFmt)
            && let [message] = args
            && let E::Call(fun, [text]) = message.kind
            && matches!(text.kind, E::Lit(lit) if matches!(lit.node, LitKind::Str(..)))
            && let ty::FnDef(format_id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.item_name(format_id).as_str() == "from_str"
            && self.tcx.inherent_impl_of_assoc(format_id).is_some_and(|owner| {
                self.tcx.type_of(owner).skip_binder().ty_adt_def().is_some_and(|def| {
                    self.tcx.is_lang_item(def.did(), LangItem::FormatArguments)
                })
            })
        {
            return Ok("assert false".into());
        }
        // Formatting primitive scalars or text reads has no observable
        // effect; the panic payload itself is outside the supported ABI.
        if tcx.is_lang_item(id, LangItem::PanicFmt)
            && let [message] = args
            && let Some(values) = self.scalar_format_args(message)
        {
            let mut lines = Vec::new();
            for (index, value) in values.into_iter().enumerate() {
                let name =
                    self.unique_local(format!("baPanicArg{}_{index}", e.hir_id.local_id.as_u32()));
                lines.push(format!(
                    "let {name}: {} = {}",
                    self.ty(self.check.expr_ty(value))?,
                    self.expr(value)?
                ));
            }
            lines.push("assert false".into());
            return Ok(block(&lines));
        }
        // Only omit a literal diagnostic. Formatted arguments can invoke
        // user code or mutate state before unwinding.
        if tcx.is_lang_item(id, LangItem::PanicFmt)
            && let [message] = args
            && let E::Call(constructor, [literal]) = message.kind
            && matches!(constructor.kind, E::Path(_))
            && let ty::FnDef(make, _) = *self.check.expr_ty(constructor).kind()
            && !make.is_local()
            && tcx.crate_name(make.krate).as_str() == "core"
            && matches!(
                tcx.item_name(make).as_str(),
                "from_str" | "from_str_nonconst"
            )
            && let E::Lit(lit) = literal.kind
            && matches!(lit.node, LitKind::Str(..))
        {
            return Ok("{ assert false }".into());
        }
        if let Some(place) = self.direct_volatile_read(e) {
            return self.expr(place);
        }
        if let Some((arg, source, dest)) = self.bit_transmute(e) {
            if source.is_integral() && dest.is_integral() {
                return self.scalar_conversion(arg, dest);
            }
            if source.is_integral() && dest.is_enum() {
                return self.checked_enum_transmute(arg, source, dest);
            }
            let value = self.expr(arg)?;
            return Ok(if source.is_floating_point() {
                format!("({value}).to_bits()")
            } else {
                format!("{}.from_bits({value})", self.ty(dest)?)
            });
        }
        if let Some(code) = self.rand_constructor(id, args)? {
            return Ok(code);
        }
        if let Some(code) = self.clock_constructor(e, id, args)? {
            return Ok(code);
        }
        if args.is_empty()
            && Self::inherent_lang_method(tcx, id, LangItem::MaybeUninit, &["uninit"])
        {
            return Ok(format!("{}.None", self.ty(self.check.expr_ty(e))?));
        }
        // The pinned vec! expansion writes the entire array into a fresh
        // uninitialized box, then immediately converts that box to a vector.
        if !id.is_local()
            && tcx.item_name(id).as_str() == "box_assume_init_into_vec_unsafe"
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && let Some(mac) = e.span.ctxt().outer_expn_data().macro_def_id
            && mac.krate == id.krate
            && tcx.item_name(mac).as_str() == "vec"
            && let [boxed] = args
            && let E::Call(write, [storage, array]) = boxed.kind
            && let E::Call(new, []) = storage.kind
            && let E::Array(_) = array.kind
            && let ty::FnDef(write_id, _) = *self.check.expr_ty(write).kind()
            && let ty::FnDef(new_id, _) = *self.check.expr_ty(new).kind()
            && write_id.krate == id.krate
            && new_id.krate == id.krate
            && tcx.item_name(write_id).as_str() == "write_box_via_move"
            && tcx.item_name(new_id).as_str() == "new_uninit"
        {
            let vector = self.unique_local(format!("baVec{}", e.hir_id.local_id.as_u32()));
            let ty = self.ty(self.check.expr_ty(e))?;
            return Ok(block(&[
                format!("let {vector}: {ty} = {}", self.expr(array)?),
                vector,
            ]));
        }
        if matches!(tcx.def_kind(id), DefKind::Ctor(..)) {
            let parent = tcx.parent(id);
            if let [arg] = args {
                if crate::types::cow_str(tcx, self.check.expr_ty(e)) {
                    let variant = tcx.item_name(parent);
                    let value = self.expr(arg)?;
                    return Ok(format!(
                        "BaCowStr.{variant} {{ field0: ({value}).clone() }}"
                    ));
                }
                if crate::types::cow_byte_slice(tcx, self.check.expr_ty(e)) {
                    let variant = tcx.item_name(parent);
                    let value = self.value(arg)?;
                    return if variant.as_str() == "Borrowed" {
                        Ok(format!(
                            "BaCowBytes.Borrowed {{ field0: (({value})[..]).to_vec() }}"
                        ))
                    } else {
                        Ok(format!("BaCowBytes.Owned {{ field0: {value} }}"))
                    };
                }
                if tcx.is_lang_item(parent, LangItem::ResultOk) {
                    if wide_int(self.check.expr_ty(arg)) {
                        return self.wide_value(arg);
                    }
                    if self.value_result_ty(self.check.expr_ty(e))
                        || self.program.functions[&self.key].error_value
                    {
                        let mut value = self.expr(arg)?;
                        if self.program.types.text_snapshot(self.check.expr_ty(arg))
                            || (!self.check.expr_ty(arg).has_param()
                                && !self.program.types.is_copy(self.check.expr_ty(arg)))
                        {
                            value = format!("({value}).clone()");
                        }
                        let result = self.constructor_name(e)?;
                        return Ok(format!("{result}.Ok({value})"));
                    }
                    // A constructed Result whose error type is not the
                    // function's own channel error can only be a value: Rust
                    // would reject it in return position. The representation
                    // is uniform, so build the std.Result constructor.
                    let constructed = result_parts(tcx, self.check.expr_ty(e))
                        .map(|pair| tcx.erase_and_anonymize_regions(pair.1));
                    let own = self.channel_error_ty();
                    if constructed.is_some() && constructed != own {
                        let mut value = self.expr(arg)?;
                        if self.program.types.text_snapshot(self.check.expr_ty(arg))
                            || (!self.check.expr_ty(arg).has_param()
                                && !self.program.types.is_copy(self.check.expr_ty(arg)))
                        {
                            value = format!("({value}).clone()");
                        }
                        let result = self.constructor_name(e)?;
                        return Ok(format!("{result}.Ok({value})"));
                    }
                    return self.text_copy_value(arg);
                }
                if tcx.is_lang_item(parent, LangItem::ResultErr) {
                    let mut value = self.expr(arg)?;
                    if self.program.types.text_snapshot(self.check.expr_ty(arg))
                        || (!self.check.expr_ty(arg).has_param()
                            && !self.program.types.is_copy(self.check.expr_ty(arg)))
                    {
                        value = format!("({value}).clone()");
                    }
                    if self.value_result_ty(self.check.expr_ty(e))
                        || self.program.functions[&self.key].error_value
                    {
                        let result = self.constructor_name(e)?;
                        return Ok(format!("{result}.Err({value})"));
                    }
                    let constructed = result_parts(tcx, self.check.expr_ty(e))
                        .map(|pair| tcx.erase_and_anonymize_regions(pair.1));
                    let own = self.channel_error_ty();
                    // When the enclosing function has no error channel at
                    // all, every constructed Err is necessarily a value.
                    if constructed.is_some() && (own.is_none() || constructed != own) {
                        let result = self.constructor_name(e)?;
                        return Ok(format!("{result}.Err({value})"));
                    }
                    let wrapper = self.program.functions[&self.key]
                        .error
                        .as_ref()
                        .ok_or("Err outside Result function")?;
                    return Ok(format!("fail {wrapper} {{ value: {value} }}"));
                }
                if tcx.is_lang_item(parent, LangItem::OptionSome) {
                    if matches!(fun.kind, E::Path(_))
                        && let Some((input, name)) = self.opaque_error_conversion(arg)
                    {
                        let value = self.value(input)?;
                        let variant = self.program.types.register_opaque_error(name);
                        return Ok(format!(
                            "Option<BaOpaqueError>.Some(BaOpaqueError.{variant} {{ value: {value} }})"
                        ));
                    }
                    if self.program.functions[&self.key].field_slice.as_ref()
                        .is_some_and(|view| view.optional_holder() && view.lender(arg.hir_id))
                    {
                        return Ok(format!(".Some({})", self.expr(arg)?));
                    }
                    let ty = self.check.expr_ty(e);
                    let option = self.constructor_ty(ty)?;
                    let snapshot = self.composite_option_snapshot(ty).unwrap_or(false);
                    let value = self.with_option_snapshot(snapshot, |lower| {
                        let value = lower.value(arg)?;
                        Ok(lower.copy_option_place(arg, value))
                    })?;
                    return Ok(format!("{option}.Some({value})"));
                }
            }
            let name = self.constructor_name(e)?;
            let mut fields = Vec::new();
            let signature = tcx.fn_sig(id).instantiate_identity().skip_binder();
            for (i, arg) in args.iter().enumerate() {
                // Static text fields own their bytes. A literal is already owned.
                let field = signature.inputs()[i];
                let value = if matches!(field.kind(), ty::Ref(_, inner, hir::Mutability::Not)
                        if matches!(inner.kind(), ty::Param(_)))
                    && crate::types::shared_slice(self.check.expr_ty_adjusted(arg))
                    && matches!(self.check.expr_ty(e).kind(), ty::Adt(_, params)
                        if params.types().any(|ty| matches!(ty.kind(), ty::Slice(_))))
                {
                    format!("(({})[..]).to_vec()", self.expr(arg)?)
                } else if self.program.functions[&self.key].snapshot_borrows
                    || (crate::types::shared_str(field)
                        && !self.program.types.borrowed(field)
                        && !matches!(arg.kind, E::Lit(_)))
                {
                    self.value(arg)?
                } else {
                    self.text_copy_value(arg)?
                };
                fields.push(format!("field{i}: {value}"));
            }
            let variant = if tcx.def_kind(parent) == DefKind::Variant {
                format!(".{}", ident(tcx.item_name(parent)))
            } else {
                String::new()
            };
            return Ok(format!("{name}{variant} {{ {} }}", fields.join(", ")));
        }
        if let [arg] = args
            && self.vec_vec_deque_conversion(id, arg, self.check.expr_ty(e))
        {
            return self.expr(arg);
        }
        if let [arg] = args
            && self.primitive_conversion(id, arg, self.check.expr_ty(e))
        {
            return self.scalar_conversion(arg, self.check.expr_ty(e));
        }
        if let [arg] = args
            && self.text_conversion(id, arg, self.check.expr_ty(e))
        {
            return Ok(format!("({}).clone()", self.expr(arg)?));
        }
        if let [arg] = args
            && let Some(value) = self.vec_sequence_conversion(id, arg, self.check.expr_ty(e))?
        {
            return Ok(value);
        }
        if let [arg] = args
            && self.path_text_conversion(id, arg, self.check.expr_ty(e))
        {
            return self.path_from_text(e, arg);
        }
        if let [arg] = args
            && let Some(value) = self.shared_slice_conversion(id, arg, self.check.expr_ty(e))?
        {
            return Ok(value);
        }
        // u32::from_be_bytes and friends combine the array bytes in order.
        // The inherent method fixes the input type to exactly [u8; N].
        if let [arg] = args
            && !id.is_local()
            && matches!(
                tcx.item_name(id).as_str(),
                "from_be_bytes" | "from_le_bytes" | "from_ne_bytes"
            )
            && let Some(imp) = tcx.impl_of_assoc(id)
            && matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: false })
            && let number = tcx.type_of(imp).instantiate_identity().skip_normalization()
            && (number.is_integral() || number.is_floating_point())
            && !wide_int(number)
        {
            let width = self.scalar_width(number).ok_or("unsupported byte width")?;
            let count = width / 8;
            let unsigned = format!("u{width}");
            let ty = self.ty(number)?;
            let suffix = e.hir_id.local_id.as_u32();
            let held = self.unique_local(format!("baFromBytes{suffix}"));
            let array_ty = format!("[u8; {count}]");
            let big_endian = self.big_endian_bytes(tcx.item_name(id).as_str());
            let mut parts = Vec::new();
            for i in 0..count {
                let shift = if big_endian { width - 8 - 8 * i } else { 8 * i };
                let element = if width == 8 {
                    format!("{held}[{i}]")
                } else {
                    format!("{held}[{i}].to_{unsigned}()")
                };
                if width == 8 {
                    parts.push(element);
                } else {
                    parts.push(format!("({element} << {shift})"));
                }
            }
            let combined = parts.join(" | ");
            let value = if number.is_floating_point() {
                format!("{ty}.from_bits({combined})")
            } else if number.is_signed() {
                format!("({combined}).to_{ty}()")
            } else if width == 8 {
                combined
            } else {
                format!("({combined})")
            };
            return Ok(block(&[
                format!("let {held}: {array_ty} = {}", self.expr(arg)?),
                value,
            ]));
        }
        if let [receiver, operands @ ..] = args
            && let Some(integer) = self.integer_impl(id)
        {
            return self.integer(e, integer, id, receiver, operands);
        }
        if let [left, right] = args
            && matches!(tcx.item_name(id).as_str(), "min" | "max" | "cmp")
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Ord, tr))
            && generic_args.skip_binder().type_at(0).is_integral()
        {
            return self.ordered_pair(e, tcx.item_name(id).as_str(), left, right);
        }

        if let [left, right] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && self.check.expr_ty(e).is_integral()
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::cmp::min" | "std::cmp::max" | "core::cmp::min" | "core::cmp::max"
            )
        {
            return self.ordered_pair(e, tcx.item_name(id).as_str(), left, right);
        }

        if let [left, right] = args
            && !id.is_local()
            && matches!(tcx.item_name(id).as_str(), "min" | "max" | "cmp")
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: true }) && {
                    let tr = tcx
                        .impl_trait_ref(imp)
                        .instantiate_identity()
                        .skip_normalization();
                    tcx.is_diagnostic_item(sym::Ord, tr.def_id)
                        && tr.self_ty().is_integral()
                        && tcx.crate_name(imp.krate).as_str() == "core"
                }
            })
        {
            return self.ordered_pair(e, tcx.item_name(id).as_str(), left, right);
        }
        if let [arg] = args
            && self.is_option_unwrap(id)
        {
            if let Some(place) = self.mutable_slice_place(e)? {
                return Ok(place);
            }
            if let Some(element) = self.checked_get(arg)? {
                return Ok(element);
            }
            let recv = self.expr(arg)?;
            return self.unwrap_option_call(e, arg, &recv, false);
        }
        if let Some(search) = self.byte_search(e, fun, args, false)? {
            return Ok(search);
        }
        // Built-in derives such as PartialEq use the intrinsic directly
        // for impossible variant pairs after comparing discriminants.
        if args.is_empty()
            && (tcx.is_intrinsic(id, sym::unreachable)
                || (tcx.lang_items().sized_trait().is_some_and(|sized| sized.krate == id.krate)
                    && matches!(
                        tcx.def_path_str(id).as_str(),
                        "core::hint::unreachable_unchecked" | "std::hint::unreachable_unchecked"
                    )))
        {
            // The caller's unsafe contract says this point cannot be reached.
            // If the contract is violated the Rust program has undefined
            // behavior, so trapping is a sound refinement.
            return Ok("{ assert false }".into());
        }
        if let [bytes] = args
            && !id.is_local()
            && tcx.is_diagnostic_item(sym::str_from_utf8_unchecked, id)
        {
            let input_ty = self.check.expr_ty(bytes).peel_refs();
            if !matches!(input_ty.kind(), ty::Slice(element) if *element == tcx.types.u8) {
                return Err("utf8 unchecked input".into());
            }
            // Valid UTF-8 is the unsafe precondition. Reuse the validator and
            // trap if the contract is violated; valid inputs are exact.
            let suffix = e.hir_id.local_id.as_u32();
            let input = self.unique_local(format!("baUtf8Unchecked{suffix}"));
            let mut raw_parts = None;
            let bytes_path = strip_trivial_hir(bytes);
            if let hir::ExprKind::Path(hir::QPath::Resolved(None, path)) = bytes_path.kind
                && let hir::def::Res::Local(local) = path.res
                && self.raw_byte_slices.contains_key(&local)
            {
                // A single HIR use inside a loop or closure can read the raw
                // slice repeatedly or after the stack frame that justified
                // its provenance. Those uses need a separate lifetime proof.
                if self
                    .tcx
                    .hir_parent_iter(bytes_path.hir_id)
                    .any(|(_, node)| {
                        matches!(
                            node,
                            hir::Node::Expr(Expr {
                                kind: E::Loop(..) | E::Closure(..),
                                ..
                            })
                        )
                    })
                {
                    return Err("raw byte slice repeated use".into());
                }
                raw_parts = self.raw_byte_slices.remove(&local);
            }
            if raw_parts.is_none()
                && let Some((source, len_expr)) = self.raw_parts_byte_source(bytes)
            {
                raw_parts = Some(RawByteSlice {
                    source,
                    len: self.expr(len_expr)?,
                });
            }
            if let Some(RawByteSlice { source, len }) = raw_parts {
                let copied = self.unique_local(format!("baUtf8Bytes{suffix}"));
                let at = self.unique_local(format!("baUtf8At{suffix}"));
                let byte = self.unique_local(format!("baUtf8Byte{suffix}"));
                let mut lines = Vec::new();
                lines.push(format!(
                    "let {input}: [Option<u8>] = ({})[..]",
                    self.expr(source)?
                ));
                lines.push(format!("let {copied}: Vec<u8> = []"));
                lines.push(format!(
                    "for {at} in 0u64..{len} {{ match {input}[{at}] {{ .Some({byte}) => {copied}.push({byte}), .None => {{ assert false }} }} }}"
                ));
                lines.push(format!(
                    "match (try std.text.from_utf8_slice({copied}[..])) {{ .Ok(baUtf8Text) => baUtf8Text, .Err(_) => {{ assert false }} }}"
                ));
                return Ok(block(&lines));
            }
            if let Some(uninit) =
                crate::program::unsafe_utf8::byte_source(self.tcx, self.check.raw, bytes)
            {
                let copied = self.unique_local(format!("baUtf8Bytes{suffix}"));
                let at = self.unique_local(format!("baUtf8At{suffix}"));
                let byte = self.unique_local(format!("baUtf8Byte{suffix}"));
                return Ok(block(&[
                    format!("let {input}: [Option<u8>] = {}", self.expr(uninit)?),
                    format!("let {copied}: Vec<u8> = []"),
                    format!(
                        "for {at} in 0u64..{input}.len() {{ match {input}[{at}] {{ .Some({byte}) => {copied}.push({byte}), .None => {{ assert false }} }} }}"
                    ),
                    format!(
                        "match (try std.text.from_utf8_slice({copied}[..])) {{ .Ok(baUtf8Text) => baUtf8Text, .Err(_) => {{ assert false }} }}"
                    ),
                ]));
            }
            return Ok(block(&[
                format!("let {input}: [u8] = {}", self.expr(bytes)?),
                format!(
                    "match (try std.text.from_utf8_slice({input})) {{ .Ok(baUtf8Text) => baUtf8Text, .Err(_) => {{ assert false }} }}"
                ),
            ]));
        }
        if let [bytes] = args
            && !id.is_local()
            && matches!(
                tcx.def_path_str(id).as_str(),
                "core::str::from_utf8" | "std::str::from_utf8"
            )
            && let Some((payload, error)) = result_parts(tcx, self.check.expr_ty(e))
            && payload.peel_refs().is_str()
        {
            let input_ty = self.check.expr_ty(bytes).peel_refs();
            if !matches!(input_ty.kind(), ty::Slice(element) if *element == tcx.types.u8) {
                return Err("utf8 input".into());
            }
            let result_ty = self.ty(self.check.expr_ty(e))?;
            let error_ty = self.ty(error)?;
            self.helper("baUtf8ErrorInfo");
            let suffix = e.hir_id.local_id.as_u32();
            let input = self.unique_local(format!("baUtf8Input{suffix}"));
            let info = self.unique_local(format!("baUtf8Info{suffix}"));
            let error_len = self.unique_local(format!("baUtf8ErrorLen{suffix}"));
            self.std_results.insert(e.hir_id);
            return Ok(block(&[
                format!("let {input}: [u8] = {}", self.expr(bytes)?),
                format!(
                    "match (try std.text.from_utf8_slice({input})) {{ .Ok(baUtf8Text) => {result_ty}.Ok(baUtf8Text), .Err(_) => {{ let {info} = baUtf8ErrorInfo({input}); if {info}[0] == 0 {{ assert false }}; let {error_len}: Option<u8> = if {info}[2] == 255 {{ Option<u8>.None }} else {{ Option<u8>.Some(({info}[2]).to_u8()) }}; {result_ty}.Err({error_ty} {{ valid_up_to: {info}[1], error_len: {error_len} }}) }} }}"
                ),
            ]));
        }
        if let [bytes] = args
            && !id.is_local()
            && matches!(
                tcx.def_path_str(id).as_str(),
                "alloc::string::String::from_utf8_unchecked" | "std::string::String::from_utf8_unchecked"
            )
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                tcx.type_of(imp).instantiate_identity().skip_normalization() == self.check.expr_ty(e)
            })
            && self.check.expr_ty(e).ty_adt_def().is_some_and(|def| {
                tcx.is_lang_item(def.did(), LangItem::String) && id.krate == def.did().krate
            })
        {
            let ty::Adt(def, params) = *self.check.expr_ty(bytes).kind() else {
                return Err("unchecked UTF-8 storage".into());
            };
            if !tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                || params.type_at(0) != tcx.types.u8
                || !self.program.types.global_allocator(params)
                || !self.expr_local(bytes).is_some_and(|local| !self.bindings.contains_key(&local))
                || !self.check.expr_adjustments(bytes).is_empty()
                || self.origin(bytes).is_some_and(|index| {
                    !self.program.functions[&self.key].owned.contains(&index)
                })
            {
                return Err("unchecked UTF-8 ownership".into());
            }
            // As with str::from_utf8_unchecked, valid UTF-8 is required
            // by Rust. Consume the Vec once and validate in Blood.
            let input = self.unique_local("baUtf8Owned".into());
            return Ok(block(&[
                format!("let {input}: Vec<u8> = move {}", self.expr(bytes)?),
                format!("match (try std.text.from_utf8_slice({input}[..])) {{ .Ok(text) => text, .Err(_) => {{ assert false }} }}"),
            ]));
        }
        if let [bytes] = args
            && !id.is_local()
            && matches!(
                tcx.def_path_str(id).as_str(),
                "alloc::string::String::from_utf8" | "std::string::String::from_utf8"
            )
            && let Some((payload, error)) = result_parts(tcx, self.check.expr_ty(e))
            && payload
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
        {
            let ty::Adt(vec_def, vec_args) = self.check.expr_ty(bytes).kind() else {
                return Err("owned utf8 input".into());
            };
            if !tcx.is_diagnostic_item(rustc_span::sym::Vec, vec_def.did())
                || vec_args.type_at(0) != tcx.types.u8
                || !self.program.types.global_allocator(vec_args)
            {
                return Err("owned utf8 input".into());
            }
            let result_ty = self.ty(self.check.expr_ty(e))?;
            let error_ty = self.ty(error)?;
            let ty::Adt(error_def, error_args) = error.kind() else {
                return Err("owned utf8 error".into());
            };
            let variant = error_def.non_enum_variant();
            let Some(utf8_error_field) = variant
                .fields
                .iter()
                .find(|field| tcx.item_name(field.did).as_str() == "error")
            else {
                return Err("owned utf8 error".into());
            };
            let Some(bytes_field) = variant
                .fields
                .iter()
                .find(|field| tcx.item_name(field.did).as_str() == "bytes")
            else {
                return Err("owned utf8 error".into());
            };
            let bytes_field_ty = bytes_field.ty(tcx, error_args).skip_normalization();
            if !matches!(bytes_field_ty.kind(), ty::Adt(def, args)
                if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did())
                    && args.type_at(0) == tcx.types.u8
                    && self.program.types.global_allocator(args))
            {
                return Err("owned utf8 error bytes".into());
            }
            let utf8_error_ty = self.ty(utf8_error_field.ty(tcx, error_args).skip_normalization())?;
            self.helper("baUtf8ErrorInfo");
            let suffix = e.hir_id.local_id.as_u32();
            let input = self.unique_local(format!("baOwnedUtf8Input{suffix}"));
            let info = self.unique_local(format!("baOwnedUtf8Info{suffix}"));
            let error_len = self.unique_local(format!("baOwnedUtf8ErrorLen{suffix}"));
            let utf8_error = self.unique_local(format!("baOwnedUtf8Error{suffix}"));
            self.std_results.insert(e.hir_id);
            return Ok(block(&[
                format!("let {input}: Vec<u8> = {}", self.expr(bytes)?),
                format!(
                    "match (try std.text.from_utf8_slice({input}[..])) {{ .Ok(baUtf8Text) => {result_ty}.Ok(baUtf8Text), .Err(_) => {{ let {info} = baUtf8ErrorInfo({input}[..]); if {info}[0] == 0 {{ assert false }}; let {error_len}: Option<u8> = if {info}[2] == 255 {{ Option<u8>.None }} else {{ Option<u8>.Some(({info}[2]).to_u8()) }}; let {utf8_error} = {utf8_error_ty} {{ valid_up_to: {info}[1], error_len: {error_len} }}; {result_ty}.Err({error_ty} {{ bytes: {input}, error: {utf8_error} }}) }} }}"
                ),
            ]));
        }
        if let [count] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::string::String::with_capacity" | "alloc::string::String::with_capacity"
            )
            && matches!(self.check.expr_ty(e).kind(), ty::Adt(def, _)
                if tcx.is_lang_item(def.did(), LangItem::String))
        {
            // Text capacity is not part of Blood's string representation and
            // capacity() is not translated. Evaluate the request exactly once;
            // the observable contents start empty.
            let suffix = e.hir_id.local_id.as_u32();
            let capacity = self.unique_local(format!("baStringCapacity{suffix}"));
            // RawVec rejects byte requests above isize::MAX before allocation.
            let max = (1u64 << (tcx.data_layout.pointer_size().bits() - 1)) - 1;
            return Ok(block(&[
                format!("let {capacity}: u64 = {}", self.expr(count)?),
                format!("assert {capacity} <= {max}u64"),
                "\"\"".into(),
            ]));
        }
        if let [count] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::vec::Vec::<T>::with_capacity" | "alloc::vec::Vec::<T>::with_capacity"
            )
            && let ty::Adt(def, types) = self.check.expr_ty(e).kind()
            && tcx.is_diagnostic_item(sym::Vec, def.did())
        {
            if let Some(node) = self.branch_stack(e) {
                self.require_tree_snapshot(node, true)?;
                let element = self.ty(node)?;
                // Rust reserves space for pointers, even though the Blood
                // stack stores each snapshot by value.
                let pointer = tcx.data_layout.pointer_size();
                let max = ((1u64 << (pointer.bits() - 1)) - 1) / pointer.bytes();
                let capacity = self.unique_local(format!("baCapacity{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("let {capacity}: u64 = {}", self.expr(count)?),
                    format!("assert {capacity} <= {max}u64"),
                    format!("Vec.with_capacity<{element}>({capacity})"),
                ]));
            }
            if self.program.types.recursive_generic(types.type_at(0)) {
                return Err("recursive generic vector capacity".into());
            }
            let element = self.ty(types.type_at(0))?;
            return Ok(format!(
                "Vec.with_capacity<{element}>({})",
                self.expr(count)?
            ));
        }
        if let [value, count] = args
            && let Some(element) = crate::program::repeated_vec_element(tcx, id, self.check.expr_ty(e))
        {
            // vec![expr; n] evaluates expr once, before n, even for n == 0.
            // User-defined Clone implementations may have observable effects.
            let custom = self.program.types.handwritten_clone_data(element);
            if !element.is_primitive() && (!self.program.types.cloneable_data(element)
                || (custom && !self.closed_copy(element))) {
                return Err(format!("vector repetition requires Clone for {element}"));
            }
            let ty = self.ty(element)?;
            let suffix = e.hir_id.local_id.as_u32();
            let item = self.unique_local(format!("baElement{suffix}"));
            let length = self.unique_local(format!("baLength{suffix}"));
            let output = self.unique_local(format!("baVector{suffix}"));
            if matches!(element.kind(), ty::Param(_)) || custom {
                let value = self.direct_value(value)?;
                let count = self.expr(count)?;
                return self.repeat_with_clone(element, value, count, [item, length, output]);
            }
            let copy = if element.is_primitive() {
                ""
            } else {
                ".clone()"
            };
            return Ok(block(&[
                format!("let {item}: {ty} = {}", self.direct_value(value)?),
                format!("let {length}: u64 = {}", self.expr(count)?),
                format!("let {output}: Vec<{ty}> = []"),
                format!("while {output}.len() < {length} {{ {output}.push({item}{copy}) }}"),
                output,
            ]));
        }
        if let [receiver, rest @ ..] = args
            && let Some(code) = self.text_or_path_call(e, id, receiver, rest)
        {
            return code;
        }
        if let [receiver, pattern] = args
            && self.inherent_slice_method(id, &["starts_with", "ends_with"])
        {
            return self.slice_affix(e, receiver, pattern, tcx.item_name(id).as_str() == "ends_with");
        }
        if let [receiver, value] = args
            && self.inherent_slice_method(id, &["contains"])
        {
            return self.slice_contains(e, receiver, value);
        }
        if let [arg, rest @ ..] = args
            && !id.is_local()
            && let Some(imp) = tcx.impl_of_assoc(id)
            && matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: false })
            && let float = tcx.type_of(imp).instantiate_identity().skip_normalization()
            && float.is_floating_point()
        {
            if let Some(code) = self.float_method(e, float, arg, tcx.item_name(id).as_str(), rest, id) {
                return code;
            }
            match (tcx.item_name(id).as_str(), rest) {
                ("abs", []) => return self.float_operation(e, float, arg, "abs", "abs", rest),
                ("from_bits", []) => {
                    return Ok(format!(
                        "{}.from_bits({})",
                        self.ty(float)?,
                        self.expr(arg)?
                    ));
                }
                (name @ ("to_be_bytes" | "to_le_bytes" | "to_ne_bytes"), []) => {
                    return self.encode_bytes(e, float, arg, name);
                }
                ("to_bits", []) => return Ok(format!("({}).to_bits()", self.expr(arg)?)),
                (name @ ("is_sign_negative" | "is_sign_positive"), []) => {
                    return self.float_sign(float, arg, name);
                }
                _ => (),
            }
        }
        if args.is_empty()
            && (self.program.types.tree_map(self.check.expr_ty(e))
                || self.program.types.tree_set(self.check.expr_ty(e)))
            && ((tcx.item_name(id).as_str() == "new"
                && tcx.crate_name(id.krate).as_str() == "alloc"
                && tcx.trait_of_assoc(id).is_none())
                || tcx.is_diagnostic_item(sym::default_fn, id))
        {
            return Ok("[]".into());
        }
        if let [value] = args
            && tcx.item_name(id).as_str() == "try_from"
            && implemented_trait(tcx, id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryFrom, tr))
            && let Some(converted) = self.array_copy_result(e, value)?
        {
            return Ok(converted);
        }
        // Widening integer try_from always succeeds, so only `.Ok` is built.
        if let [value] = args
            && implemented_trait(tcx, id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryFrom, tr))
            && let Some((dest, error)) = result_parts(tcx, self.check.expr_ty(e))
        {
            let source = self.check.expr_ty(value);
            if source.is_integral()
                && dest.is_integral()
                && !crate::types::wide_int(source)
                && !crate::types::wide_int(dest)
            {
                let bounds = |ty: Ty<'tcx>| {
                    let (size, signed) = ty.int_size_and_signed(tcx);
                    if signed {
                        (size.signed_int_min(), size.signed_int_max())
                    } else {
                        (0, size.unsigned_int_max() as i128)
                    }
                };
                let (min, max) = bounds(source);
                let (lower, upper) = bounds(dest);
                if min >= lower && max <= upper {
                    let source_name = self.ty(source)?;
                    let target = self.ty(dest)?;
                    let temp = self.unique_local(format!("baTfVal{}", e.hir_id.local_id.as_u32()));
                    let converted = if target == source_name {
                        temp.clone()
                    } else {
                        format!("{temp}.to_{target}()")
                    };
                    // `From` conversions have an uninhabited error, which any
                    // Blood type can stand in for.
                    let result = if error.is_never() {
                        format!("std.Result<{target}, ()>")
                    } else {
                        self.ty(self.check.expr_ty(e))?
                    };
                    self.std_results.insert(e.hir_id);
                    return Ok(block(&[
                        format!("let {temp}: {source_name} = {}", self.expr(value)?),
                        format!("{result}.Ok({converted})"),
                    ]));
                }
            }
        }
        // std::mem::take replaces the place with the type default and
        // returns the old value: exactly blood's std.mem.replace. Only
        // derived/builtin defaults are exact; a handwritten Default stays
        // out because invoking it is user code the gate cannot see here.
        if let [dest] = args
            && matches!(
                tcx.def_path_str(id).as_str(),
                "core::mem::take" | "std::mem::take"
            )
        {
            let inner = self.check.expr_ty(dest).peel_refs();
            let Some(default) = self.derived_default(inner) else {
                return Err("mem::take default".into());
            };
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(dest, &mut lines)? else {
                return Err("mem::take place".into());
            };
            lines.push(format!("std.mem.replace(mut {place}, {default})"));
            return Ok(block(&lines));
        }
        if args.is_empty()
            && tcx.is_diagnostic_item(sym::default_fn, id)
            && let Some(value) = self.derived_default(self.check.expr_ty(e))
        {
            return Ok(value);
        }
        if let [source] = args
            && tcx.item_name(id).as_str() == "from"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::From, tr))
            && self.structural_heap(self.check.expr_ty(e))
        {
            return self.heap_from_vec(e, source);
        }
        // <String as From<&str>>::from is exactly a text copy, while
        // <String as From<char>>::from encodes exactly one Unicode scalar.
        // Both impls live in alloc and the call resolves to the trait method,
        // so the implementing type is the first generic argument.
        if let [source] = args
            && tcx.item_name(id).as_str() == "from"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::From, tr))
            && let Some(self_ty) = generic_args.skip_binder().get(0).and_then(|a| a.as_type())
            && self_ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
        {
            let source_ty = self.check.expr_ty(source);
            if source_ty.peel_refs().is_str() {
                return Ok(format!("({}).clone()", self.expr(source)?));
            }
            if source_ty.is_char() {
                return Ok(format!("std.text.from_scalar({})", self.expr(source)?));
            }
        }
        if !id.is_local()
            && tcx.item_name(id).as_str() == "new"
            && let ty::Adt(def, _) = self.check.expr_ty(e).kind()
        {
            if let [arg] = args
                && matches!(fun.kind, E::Path(_))
                && tcx.trait_of_assoc(id).is_none()
                && let Some(owner) = tcx.impl_of_assoc(id)
                && tcx.type_of(owner).skip_binder().ty_adt_def() == Some(*def)
            {
                if tcx.is_diagnostic_item(sym::RefCell, def.did()) {
                    return self.owned_refcell(self.check.expr_ty(e), arg);
                }
                if self.program.types.shared_handle_data(self.check.expr_ty(e)) {
                    // The handle itself is erased only for inert data. Move the
                    // argument exactly once into the shared snapshot.
                    return self.value(arg);
                }
            }
            if def.is_box()
                && tcx.crate_name(id.krate).as_str() == "alloc"
                && let [arg] = args
            {
                let boxed = self.check.expr_ty(e);
                self.ty(boxed)?;
                let value = self.expr(arg)?;
                if self.program.types.boxed_value(boxed).is_some() {
                    return Ok(format!("std.Box.new({value})"));
                }
                return Ok(value);
            }
            if tcx.is_diagnostic_item(sym::Cell, def.did())
                && matches!(self.check.expr_ty(e).kind(), ty::Adt(_, cell_args) if cell_args.type_at(0).is_primitive())
                && let [x] = args
            {
                return self.expr(x);
            }
            if args.is_empty()
                && tcx.crate_name(id.krate).as_str() == "alloc"
                && tcx.trait_of_assoc(id).is_none()
                && self.structural_heap(self.check.expr_ty(e))
            {
                return Ok(format!("{} {{ data: [] }}", self.ty(self.check.expr_ty(e))?));
            }
            if tcx.is_diagnostic_item(sym::Vec, def.did()) && args.is_empty() {
                return Ok("[]".into());
            }
            if (tcx.is_diagnostic_item(rustc_span::Symbol::intern("VecDeque"), def.did())
                || tcx.is_diagnostic_item(rustc_span::Symbol::intern("LinkedList"), def.did()))
                && args.is_empty()
            {
                return Ok("[]".into());
            }
            if tcx.is_lang_item(def.did(), LangItem::String) && args.is_empty() {
                return Ok("\"\"".into());
            }
        }
        let enclosing = tcx.parent(self.id);
        if self.key.args.is_none()
            && matches!(tcx.def_kind(enclosing), DefKind::Trait)
            && tcx.trait_of_assoc(id) == Some(enclosing)
        {
            return self.call_operation_with_site(
                e,
                enclosing,
                id,
                &args.iter().collect::<Vec<_>>(),
                false,
                Some(generic_args.skip_binder()),
            );
        }
        if self.key.args.is_none()
            && let Some(owner) = tcx.trait_of_assoc(id)
        {
            let direct = self.program.functions[&self.key]
                .traits
                .iter()
                .any(|&(candidate, _)| candidate == owner);
            let projected = generic_args
                .skip_binder()
                .iter()
                .filter_map(|arg| arg.as_type())
                .flat_map(|ty| {
                    ty.walk()
                        .filter_map(|arg| arg.as_type())
                        .collect::<Vec<_>>()
                })
                .any(|ty| {
                    let ty::Alias(_, alias) = ty.peel_refs().kind() else {
                        return false;
                    };
                    let ty::AliasTyKind::Projection { def_id: assoc } = alias.kind else {
                        return false;
                    };
                    let ty::Param(param) = alias.args.type_at(0).kind() else {
                        return false;
                    };
                    let outer = tcx.parent(assoc);
                    self.program.functions[&self.key]
                        .traits
                        .contains(&(outer, param.index))
                });
            let proven = generic_args
                .skip_binder()
                .iter()
                .find_map(|arg| arg.as_type())
                .is_some_and(|ty| {
                    matches!(ty.peel_refs().kind(), ty::Param(_))
                        && self.trait_bound_proven(owner, ty)
                });
            if direct || projected || proven {
                return self.call_operation_with_site(
                    e,
                    owner,
                    id,
                    &args.iter().collect::<Vec<_>>(),
                    false,
                    Some(generic_args.skip_binder()),
                );
            }
        }
        let (target, types) = self.resolved(id, generic_args.skip_binder());
        if target == id
            && !id.is_local()
            && !self.program.functions.contains_key(&Key::original(target))
            && tcx.trait_of_assoc(id).is_some()
            && tcx.defaultness(id).has_value()
            && self.result_exits.contains(&e.hir_id)
            && self.key.is_original()
            && self.program.functions[&self.key].params.len() == args.len()
            && let [owner, ..] = args
            && matches!(self.check.expr_ty(owner).kind(), ty::Ref(_, t, hir::Mutability::Mut)
                if t.ty_adt_def().is_some_and(|def| def.did().is_local()))
            && self.state_owner(owner)
        {
            return self.state_default(e, id, types, args);
        }
        let can_inline = if target.is_local() {
            matches!(fun.kind, E::Path(_)) && args.len() == 2
                && self.inline_dynamic_argument(target, &args[1])
        } else {
            !self.program.functions.contains_key(&Key::original(target))
        };
        if can_inline
            && let Some(code) =
                self.inline_mir_call(target, types, e, &args.iter().collect::<Vec<_>>())?
        {
            return Ok(code);
        }
        self.invoke_at(e, target, types, &args.iter().collect::<Vec<_>>())
    }

    // The shared operation trait is available on a generic caller. A
    // specialization must instead resolve the actual implementation before
    // erasing the borrow to a trait object.
    fn inline_dynamic_argument(&self, target: DefId, arg: &'tcx Expr<'tcx>) -> bool {
        crate::types::dynamic(self.check.expr_ty_adjusted(arg)).is_some()
            && self.program.functions.get(&Key::original(target)).is_none_or(|f| {
                f.todo.is_some() || f.format_object.is_some()
                    || (f.shared_operation.is_some() && self.key.args.is_some())
            })
    }

    fn static_caller_location(&self, span: rustc_span::Span) -> Code {
        // Mirror rustc_middle::mir::consts::TyCtxt::span_as_caller_location:
        // use the outermost expansion cause, the macro remap scope, the
        // 1-based line, and the displayed column plus one.
        let topmost = span.ctxt().outer_expn().expansion_cause().unwrap_or(span);
        let line = self.tcx.sess.source_map().lookup_char_pos(topmost.lo());
        let file = line
            .file
            .name
            .display(rustc_span::RemapPathScopeComponents::MACRO)
            .to_string_lossy();
        let file = string_literal(&file)?;
        Ok(format!(
            "BaLocation {{ file: {file}, line: {}u32, column: {}u32 }}",
            line.line as u32,
            line.col_display as u32 + 1,
        ))
    }

    fn caller_location(&mut self, span: rustc_span::Span) -> Code {
        let function = &self.program.functions[&self.key];
        if !self.in_closure
            && let Some(index) = function.caller_context
        {
            // In a tracked body rustc forwards the current caller context to
            // another tracked callee instead of rebasing it at this line.
            return Ok(function.params[index].0.clone());
        }
        if !self.in_closure && track_caller(self.tcx, self.id) {
            return Err("missing caller context".into());
        }
        self.static_caller_location(span)
    }

    fn invoke_at(
        &mut self,
        site: &'tcx Expr<'tcx>,
        target: DefId,
        types: ty::GenericArgsRef<'tcx>,
        args: &[&'tcx Expr<'tcx>],
    ) -> Code {
        if args.is_empty() && crate::program::panic_location_caller(self.tcx, target) {
            return self.caller_location(site.span);
        }
        let key = self.call_key(target, types)?;
        if key.is_original()
            && self.program.functions.get(&key).is_some_and(|f| !f.loan_operations.is_empty())
            && let Some(result) = self.loan_writeback(site, key, types, args)
        {
            return Ok(result);
        }
        if self
            .program
            .functions
            .get(&Key::original(target))
            .is_some_and(|f| f.display_fmt)
        {
            let [value, formatter] = args else {
                return Err("formatter arguments".into());
            };
            if !self.fmt_param_use(formatter) {
                return Err("forwarding an unrelated formatter".into());
            }
            let buf = self.fmt_buffer().ok_or("missing formatter")?;
            let text = self.invoke_instantiated(key, &[*value], None, Some(types), None, None)?;
            return Ok(format!("{{ {buf}.push({text}) }}"));
        }
        let start = self.calls.len();
        // Rust reports the method name, excluding the receiver and dot.
        let span = match site.kind {
            E::MethodCall(segment, ..) => segment.ident.span,
            _ => site.span,
        };
        let code = self.invoke_instantiated(key, args, None, Some(types), None, Some((site.hir_id, span)))?;
        // The result can retain a slice passed through a temporary owned
        // snapshot. Cloning a lifetime-bearing aggregate only copies the view.
        if let ty::Adt(_, output_args) = self.check.expr_ty(site).kind()
            && output_args.regions().next().is_some()
            && args.iter().any(|arg| crate::types::shared_slice(self.check.expr_ty(arg)))
            && self.calls[start..].iter().any(|call| {
                call.target != key
                    && self.program.functions.get(&call.target).is_some_and(|f| f.snapshot_borrows)
            })
        {
            return Err("borrowed aggregate from temporary slice snapshot".into());
        }
        // A local array-view specialization may exist without a matching
        // fixed-array specialization. Only foreign calls need error bridging.
        if target.is_local() {
            return Ok(code);
        }
        let callee = &self.program.functions[&key];
        if callee.error.is_none() || callee.error_value {
            return Ok(code);
        }
        // The dependency's nominal failure wrapper is distinct from the
        // caller's even for the same Rust E. Cross the boundary as Result<T,E>
        // so a local '?' or tail return raises only the caller's wrapper.
        let captured = self.capture_invocation(start, code)?;
        let result_ty = self.ty(self.check.expr_ty(site))?;
        self.std_results.insert(site.hir_id);
        self.normalize_capture(captured, result_ty)
    }

    // A temporary mutable slice reference cannot be a Blood value, but the
    // checked `unwrap()` forms above are just indexed places. Returning the
    // place itself makes reads copy at use time and assignments write the
    // original element rather than a detached snapshot.
    pub(super) fn mutable_slice_place(
        &mut self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        self.mutable_slice_place_at(e, None)
    }

    pub(super) fn mutable_slice_place_at(
        &mut self,
        e: &'tcx Expr<'tcx>,
        setup: Option<&mut Vec<String>>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, option, [], _) = e.kind else {
            return Ok(None);
        };
        let Some(unwrap) = self.check.type_dependent_def_id(e.hir_id) else {
            return Ok(None);
        };
        if !self.is_option_unwrap(unwrap)
            || !matches!(
                self.check.expr_ty(e).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Ok(None);
        }
        let E::MethodCall(_, receiver, args, _) = option.kind else {
            return Err("mutable reference unwrap".into());
        };
        let Some(id) = self.check.type_dependent_def_id(option.hir_id) else {
            return Err("mutable slice method".into());
        };
        let name = self.tcx.item_name(id);
        let name = name.as_str();
        let core_slice = !id.is_local()
            && self.tcx.crate_name(id.krate).as_str() == "core"
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                self.tcx
                    .type_of(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .is_slice()
            });
        let receiver_map_ty = self.check.expr_ty(receiver).peel_refs();
        let tree_map = name == "get_mut"
            && self.tcx.crate_name(id.krate).as_str() == "alloc"
            && self.tcx.trait_of_assoc(id).is_none()
            && self.program.types.tree_map(receiver_map_ty)
            && match receiver_map_ty.kind() {
                ty::Adt(def, _) => self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                    self.tcx.type_of(imp).skip_binder().ty_adt_def() == Some(*def)
                }),
                _ => false,
            };
        if (!core_slice || !matches!(name, "get_mut" | "first_mut" | "last_mut")) && !tree_map {
            return Err("mutable reference unwrap".into());
        }
        let ty::Adt(option_def, option_args) = self.check.expr_ty(option).kind() else {
            return Err("mutable slice option".into());
        };
        if !self.tcx.is_lang_item(option_def.did(), LangItem::Option)
            || !matches!(
                option_args.type_at(0).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
            || !matches!(
                self.check.expr_ty_adjusted(receiver).kind(),
                ty::Ref(_, _, hir::Mutability::Mut)
            )
        {
            return Err("mutable slice receiver".into());
        }
        let mut receiver_lines = Vec::new();
        let Some(base) = self.exclusive_place(receiver, &mut receiver_lines)? else {
            return Err("mutable slice receiver".into());
        };
        if let Some(lines) = setup {
            lines.extend(receiver_lines);
            let n = option.hir_id.local_id.as_u32();
            if tree_map {
                let [key_expr] = args else {
                    return Err("mutable map lookup shape".into());
                };
                let ty::Adt(_, map_args) = receiver_map_ty.kind() else {
                    return Err("mutable map lookup receiver".into());
                };
                let stored_key = map_args.type_at(0);
                let value = map_args.type_at(1);
                if !self.blood_ordered(stored_key)
                    || wide_int(stored_key)
                    || !self.program.types.snapshot_cloneable_data(value)
                {
                    return Err("mutable map lookup requires ordered snapshot data".into());
                }
                if !self.borrowed_key(key_expr, stored_key) {
                    return Err("mutable map lookup key".into());
                }
                let k = self.unique_local(format!("baMutMapKey{n}"));
                let at = self.unique_local(format!("baMutMapAt{n}"));
                lines.push(format!("let {k}: {} = {}", self.ty(stored_key)?, self.expr(key_expr)?));
                lines.push(format!("let {at}: u64 = 0"));
                lines.push(format!(
                    "while {at} < {base}.len() && {base}[{at}].0 < {k} {{ {at} = {at} + 1 }}"
                ));
                lines.push(format!("assert {at} < {base}.len() && {base}[{at}].0 == {k}"));
                return Ok(Some(format!("{base}[{at}].1")));
            }
            return match (name, args) {
                ("first_mut", []) => {
                    lines.push(format!("assert {base}.len() > 0"));
                    Ok(Some(format!("{base}[0]")))
                }
                ("last_mut", []) => {
                    lines.push(format!("assert {base}.len() > 0"));
                    Ok(Some(format!("{base}[{base}.len() - 1]")))
                }
                ("get_mut", [index]) if self.check.expr_ty(index).is_usize() => {
                    let at = self.unique_local(format!("baMutAt{n}"));
                    lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
                    lines.push(format!("assert {at} < {base}.len()"));
                    Ok(Some(format!("{base}[{at}]")))
                }
                _ => Err("mutable slice access shape".into()),
            };
        }
        if !receiver_lines.is_empty() {
            return Err("computed mutable slice receiver".into());
        }
        let place = match (name, args) {
            ("first_mut", []) => format!("{base}[0]"),
            ("last_mut", []) => format!("{base}[{base}.len() - 1]"),
            ("get_mut", [index])
                if self.check.expr_ty(index).is_usize() && self.repeatable_index(index) =>
            {
                format!("{base}[{}]", self.expr(index)?)
            }
            _ => return Err("mutable slice access shape".into()),
        };
        Ok(Some(place))
    }

    // slice.get(i).unwrap() and slice[i] trap on the same indices. Map lookups
    // and range arguments share the method name but not that meaning.
    fn checked_get(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let Some((target, index)) = self.slice_get(e) else {
            return Ok(None);
        };
        let array = self.expr(target)?;
        Ok(Some(format!("({array})[{}]", self.expr(index)?)))
    }

    fn slice_get(&self, e: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        if let E::MethodCall(_, target, [index], _) = e.kind
            && let Some(get) = self.check.type_dependent_def_id(e.hir_id)
            && self.tcx.item_name(get).as_str() == "get"
            && self.tcx.crate_name(get.krate).as_str() == "core"
            && let ty::Ref(_, inner, _) = self.check.expr_ty_adjusted(target).kind()
            && matches!(inner.kind(), ty::Slice(..))
            && self.check.expr_ty(index) == self.tcx.types.usize
        {
            return Some((target, index));
        }
        None
    }

    fn plain_then_output(&self, output: Ty<'tcx>) -> bool {
        self.plain_copy_data(output)
            && (!self.program.types.borrowed(output) || self.program.types.owned_text(output))
    }

    // A then_some payload is prebuilt before the boolean selects it. That is
    // exact only for data whose Blood representation owns every field: any
    // hidden reference would become a view that could escape the Option, and
    // an unresolved generic has no such proof. cloneable_data separately
    // rejects interior mutability, unions and destructors after normalizing
    // the aliases it can prove; unresolved aliases stay rejected here.
    fn owned_then_some_payload(&self, output: Ty<'tcx>) -> bool {
        // Blood materializes shared text as owned strings in a plain tuple.
        // Check each component explicitly so a record cannot hide a borrow.
        if let ty::Adt(def, args) = output.kind()
            && self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
            && let ty::Tuple(fields) = args.type_at(0).kind()
            && fields
                .iter()
                .all(|field| field.is_primitive() || crate::types::shared_str(field))
        {
            return true;
        }
        self.owned_then_some_data_at(output, 0, &mut Vec::new())
    }

    fn owned_then_some_data_at(
        &self,
        ty: Ty<'tcx>,
        depth: u32,
        visiting: &mut Vec<Ty<'tcx>>,
    ) -> bool {
        if depth > 16 {
            return false;
        }
        if visiting.contains(&ty) {
            return true;
        }
        if self.borrowed_ty(ty) || ty.has_non_region_param() || ty.has_aliases() {
            return false;
        }
        if !self.program.types.cloneable_data(ty) {
            return false;
        }
        visiting.push(ty);
        let result = match ty.kind() {
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.owned_then_some_data_at(field, depth + 1, visiting)),
            ty::Array(inner, _) | ty::Slice(inner) => {
                self.owned_then_some_data_at(*inner, depth + 1, visiting)
            }
            ty::Adt(def, args) => {
                let args_owned = args.iter().filter_map(|arg| arg.as_type()).all(|part| {
                    self.owned_then_some_data_at(part, depth + 1, visiting)
                });
                let structural = def.did().is_local()
                    || self.program.types.external_type(def.did()).is_ok();
                args_owned
                    && (!structural
                        || def.all_fields().all(|field| {
                            let field_ty = self
                                .tcx
                                .type_of(field.did)
                                .instantiate(self.tcx, args)
                                .skip_normalization();
                            self.owned_then_some_data_at(field_ty, depth + 1, visiting)
                        }))
            }
            _ => true,
        };
        visiting.pop();
        result
    }

    fn slice_view_can_escape(&self) -> Result<bool, String> {
        let sig = normalized_signature(self.tcx, self.key)?;
        let can_hold_view = |ty: Ty<'tcx>| {
            ty.walk().any(|arg| {
                arg.as_region().is_some() || arg.as_type().is_some_and(|t| t.is_ref())
            })
        };
        let can_store = sig.inputs().iter().any(|t| {
            matches!(t.kind(), ty::Ref(_, inner, hir::Mutability::Mut) if can_hold_view(*inner))
        });
        Ok(can_hold_view(sig.output()) || can_store)
    }

    fn subslice_or_alias(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<(String, String, String)>, String> {
        if let Some(alias) = self.mutable_range_alias(receiver) {
            return Ok(Some((alias.base, alias.start, alias.end)));
        }
        self.subslice_dest(receiver, lines)
    }

    fn rotation_place(&mut self, receiver: &'tcx Expr<'tcx>, lines: &mut Vec<String>) -> Code {
        let mut target = receiver;
        while let E::AddrOf(_, _, inner) | E::DropTemps(inner) = target.kind {
            target = inner;
        }
        if let E::Index(base, range, _) = target.kind
            && (self.partial_range(range) || self.range_full(range))
        {
            let base_ty = self.check.expr_ty(base).peel_refs();
            if !matches!(base_ty.kind(), ty::Slice(_) | ty::Array(..))
                && !base_ty
                    .ty_adt_def()
                    .is_some_and(|d| self.tcx.is_diagnostic_item(sym::Vec, d.did()))
            {
                return Err("rotate through overloaded index".into());
            }
            let base = self
                .exclusive_place(base, lines)?
                .ok_or("rotate of a non-place")?;
            let (start, end, valid) = self.slice_bounds(&base, range, lines)?;
            lines.push(format!("assert {valid}"));
            // For an open end, evaluate base.len() before the mutable borrow.
            let limit = self.unique_local(format!("baLimit{}", range.hir_id.local_id.as_u32()));
            lines.push(format!("let {limit}: u64 = {end}"));
            return Ok(format!("{base}[{start}..{limit}]"));
        }
        self.exclusive_place(receiver, lines)?
            .ok_or_else(|| "rotate of a non-place".into())
    }

    pub(super) fn slice_bounds(
        &mut self,
        source_name: &str,
        range: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(String, String, String), String> {
        // Rust evaluates both endpoints, in field order, even for an
        // invalid range. Guard the Blood view before slicing.
        let n = range.hir_id.local_id.as_u32();
        let len = format!("{source_name}.len()");
        let (start, mut end, inclusive) = if let Some(bounds) = self.range_bounds(range, lines)? {
            bounds
        } else if self.program.types.usize_range_inclusive(self.check.expr_ty(range)) {
            // SliceIndex locates an exhausted range just past the last
            // element. Check against the length before incrementing so
            // usize::MAX is a failed lookup even for an exhausted range.
            let held = self.unique_local(format!("baSliceRange{n}"));
            let end = self.unique_local(format!("baSliceEnd{n}"));
            let start = self.unique_local(format!("baSliceStart{n}"));
            lines.push(format!(
                "let {held}: {} = {}",
                self.ty(self.check.expr_ty(range))?,
                self.expr(range)?
            ));
            lines.push(format!(
                "let {end}: u64 = if {held}.end < {len} {{ {held}.end + 1u64 }} else {{ {held}.end }}"
            ));
            lines.push(format!(
                "let {start}: u64 = if {held}.exhausted {{ {end} }} else {{ {held}.start }}"
            ));
            let valid = format!("{held}.end < {len} && {start} <= {end}");
            return Ok((start, end, valid));
        } else if self.range_full(range) {
            ("0u64".into(), len.clone(), false)
        } else if self.partial_range(range)
            && let E::Struct(_, [field], hir::StructTailExpr::None) = range.kind
        {
            let bound = self.unique_local(format!("baBound{n}"));
            lines.push(format!("let {bound}: u64 = {}", self.expr(field.expr)?));
            if field.ident.name.as_str() == "start" {
                (bound, len.clone(), false)
            } else {
                let def = self.check.expr_ty(range).ty_adt_def().unwrap();
                let inclusive = self.tcx.is_lang_item(def.did(), LangItem::RangeToInclusive);
                ("0u64".into(), bound, inclusive)
            }
        } else {
            return Err("slice access shape".into());
        };
        let valid = if inclusive {
            // Check before incrementing, including for usize::MAX.
            let valid = format!("{end} < {len} && {start} <= ({end} + 1u64)");
            end = format!("({end} + 1u64)");
            valid
        } else {
            format!("{start} <= {end} && {end} <= {len}")
        };
        Ok((start, end, valid))
    }

    // str::get returns an immutable subslice only when both endpoints lie on
    // UTF-8 boundaries. Range endpoints are evaluated once, in Rust's order,
    // before the boundary checks; the returned text is an owned snapshot.
    fn str_get(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: DefId,
    ) -> Result<Option<String>, String> {
        if !self.str_method(id, "get")
            || !self.check.expr_ty_adjusted(receiver).peel_refs().is_str()
        {
            return Ok(None);
        }
        let [range] = args else {
            return Err("text get arity".into());
        };
        if !self.partial_range(range) && !self.range_full(range) {
            return Err("text get index".into());
        }
        let n = e.hir_id.local_id.as_u32();
        let source = self.unique_local(format!("baTextGet{n}"));
        let option = self.ty(self.check.expr_ty(e))?;
        let mut lines = vec![format!(
            "let {source}: str = ({})[0..].clone()",
            self.expr(receiver)?
        )];
        let (start, end, valid) = self.slice_bounds(&source, range, &mut lines)?;
        lines.push(format!(
            "if {valid} && std.text.is_char_boundary({source}, {start}) && std.text.is_char_boundary({source}, {end}) {{ {option}.Some(({source}[{start}..{end}]).clone()) }} else {{ {option}.None }}"
        ));
        Ok(Some(block(&lines)))
    }

    // Shared elements can be copied as immutable snapshots. Range access
    // and slice splits also keep a view into the original storage.
    fn slice_access(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        name: &str,
        id: DefId,
    ) -> Result<Option<String>, String> {
        if !self.inherent_slice_method(
            id,
            &[
                "get",
                "first",
                "last",
                "split_first",
                "split_last",
                "split_at_checked",
                "split_at",
            ],
        ) {
            return Ok(None);
        }
        let output = self.check.expr_ty(e);
        if !self.program.types.snapshot_output(output) {
            return Err("non-immutable slice access".into());
        }
        if matches!(name, "split_at_checked" | "split_at")
            && self
                .check
                .expr_ty(receiver)
                .walk()
                .filter_map(|arg| arg.as_type())
                .any(|ty| matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)))
        {
            return Err(format!("mutable {name} receiver"));
        }
        // The remainder borrows the source. Rebinding an &mut &[T]
        // cursor would overwrite its lender in Blood while the view is live.
        if matches!(name, "split_first" | "split_last" | "split_at_checked" | "split_at")
            && (!crate::types::shared_slice(self.check.expr_ty_adjusted(receiver))
                || self.slice_view_can_escape()?)
        {
            return Err(format!("escaping {name} view"));
        }
        let n = e.hir_id.local_id.as_u32();
        let source_name = self.unique_local(format!("baAccess{n}"));
        let source_ty = match self.array_chunks_local(receiver) {
            Some((_, view)) => format!("Vec<{}>", view.array_ty),
            None => self.ty(self.check.expr_ty_adjusted(receiver))?,
        };
        let option = self.ty(output)?;
        let mut lines = vec![format!(
            "let {source_name}: {source_ty} = {}",
            self.expr(receiver)?
        )];
        if let ("get", [range]) = (name, args)
            && self.check.expr_ty(range) != self.tcx.types.usize
        {
            let (start, end, valid) = self.slice_bounds(&source_name, range, &mut lines)?;
            lines.push(format!(
                "if {valid} {{ {option}.Some({source_name}[{start}..{end}]) }} else {{ {option}.None }}"
            ));
            return Ok(Some(block(&lines)));
        }
        let witness = if let ty::Slice(element) = self.check.expr_ty_adjusted(receiver).peel_refs().kind()
            && matches!(element.kind(), ty::Param(_))
            && self.storable.contains(&self.ty(*element)?)
            && self.tcx.type_is_copy_modulo_regions(
                ty::TypingEnv::post_analysis(self.tcx, self.id), *element)
        {
            Some(self.copy_witness(*element)?)
        } else {
            None
        };
        let some = |index: String| match &witness {
            Some(copy) => format!("{option}.Some({copy}.copy_value({source_name}[{index}]))"),
            None => format!("{option}.Some((({source_name}[{index}])).clone())"),
        };
        let result = match (name, args) {
            ("get", [index]) if self.check.expr_ty(index) == self.tcx.types.usize => {
                let index_name = self.unique_local(format!("baAccessIndex{n}"));
                lines.push(format!("let {index_name}: u64 = {}", self.expr(index)?));
                format!(
                    "if {index_name} < {source_name}.len() {{ {} }} else {{ {option}.None }}",
                    some(index_name.clone())
                )
            }
            ("split_at_checked" | "split_at", [index]) => {
                // Evaluate the receiver before the index, even for an invalid split.
                let mid = self.unique_local(format!("baMid{n}"));
                lines.push(format!("let {mid}: u64 = {}", self.expr(index)?));
                let pair = format!("({source_name}[0..{mid}], {source_name}[{mid}..])");
                if name == "split_at" {
                    // The first slice checks the upper bound before producing either view.
                    pair
                } else {
                    format!(
                        "if {mid} <= {source_name}.len() {{ {option}.Some({pair}) }} else {{ {option}.None }}"
                    )
                }
            }
            ("split_first", []) => format!(
                "if {source_name}.len() > 0 {{ {option}.Some((({source_name}[0]).clone(), {source_name}[1..])) }} else {{ {option}.None }}"
            ),
            ("split_last", []) => {
                let last = self.unique_local(format!("baLast{n}"));
                let present = block(&[
                    format!("let {last} = {source_name}.len() - 1u64"),
                    format!(
                        "{option}.Some((({source_name}[{last}]).clone(), {source_name}[0..{last}]))"
                    ),
                ]);
                format!("if {source_name}.len() > 0 {present} else {{ {option}.None }}")
            }
            ("first", []) => format!(
                "if {source_name}.len() > 0 {{ {} }} else {{ {option}.None }}",
                some("0".into())
            ),
            ("last", []) => format!(
                "if {source_name}.len() > 0 {{ {} }} else {{ {option}.None }}",
                some(format!("{source_name}.len() - 1"))
            ),
            _ => return Err("slice access shape".into()),
        };
        lines.push(result);
        Ok(Some(block(&lines)))
    }

    fn reader(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Param(p)
            if self.program.functions[&self.key].readers.contains(&p.index))
    }

    // reader.take(limit).read_to_string(&mut text).ok(), on a moved reader.
    fn read_text(&mut self, call: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let io = |lower: &Self, e: &Expr<'_>| {
            lower
                .check
                .type_dependent_def_id(e.hir_id)
                .is_some_and(|id| {
                    lower
                        .tcx
                        .trait_of_assoc(id)
                        .is_some_and(|tr| crate::program::is_io_read(lower.tcx, tr))
                })
        };
        let E::MethodCall(read, source, [text], _) = call.kind else {
            return Ok(None);
        };
        let E::MethodCall(take, reader, [limit], _) = source.kind else {
            return Ok(None);
        };
        if read.ident.name.as_str() != "read_to_string"
            || take.ident.name.as_str() != "take"
            || !io(self, call)
            || !io(self, source)
            || !matches!(reader.kind, E::Path(_))
            || !self.reader(self.check.expr_ty(reader))
            || !self.check.expr_adjustments(reader).is_empty()
        {
            return Ok(None);
        }
        let E::AddrOf(hir::BorrowKind::Ref, _, text) = text.kind else {
            return Ok(None);
        };
        self.helper("baReadText");
        Ok(Some(format!(
            "baReadText({}, {}, mut {})",
            self.expr(reader)?,
            self.expr(limit)?,
            self.expr(text)?
        )))
    }

    pub(super) fn helper(&self, name: &'static str) {
        self.program
            .types
            .helpers
            .borrow_mut()
            .insert(name.to_owned());
    }

    fn parse_error_types(&mut self, error: Ty<'tcx>) -> Result<(String, String), String> {
        let ty::Adt(def, args) = *error.kind() else {
            return Err("numeric parse error type".into());
        };
        if !def.is_struct() {
            return Err("numeric parse error shape".into());
        }
        let [field] = def.non_enum_variant().fields.raw.as_slice() else {
            return Err("numeric parse error layout".into());
        };
        if field.name.as_str() != "kind" {
            return Err("numeric parse error field".into());
        }
        let kind = self.ty(field.ty(self.tcx, args).skip_normalization())?;
        Ok((self.ty(error)?, kind))
    }

    fn float_parser(&self, number: Ty<'tcx>) -> Option<&'static str> {
        // Parsing f32 through f64 would introduce double rounding.
        let helper = match number.kind() {
            ty::Float(ty::FloatTy::F32) => "baParseF32",
            ty::Float(ty::FloatTy::F64) => "baParseF64",
            _ => return None,
        };
        self.helper(helper);
        Some(helper)
    }

    // Only an empty input yields ParseFloatError::Empty. Even a lone sign is Invalid.
    fn float_parse_result(&mut self, call: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let E::MethodCall(_, text, [], _) = call.kind else {
            return Ok(None);
        };
        let Some((number, error)) = result_parts(self.tcx, self.check.expr_ty(call)) else {
            return Ok(None);
        };
        let input = self.check.expr_ty(text).peel_refs();
        if !(input.is_str()
            || input.ty_adt_def().is_some_and(|d| self.tcx.is_lang_item(d.did(), LangItem::String)))
            || !self.check.type_dependent_def_id(call.hir_id)
                .is_some_and(|id| self.str_method(id, "parse"))
        {
            return Ok(None);
        }
        let Some(helper) = self.float_parser(number) else {
            return Ok(None);
        };
        let (error, kind) = self.parse_error_types(error)?;
        let number = self.ty(number)?;
        let source = self.expr(text)?;
        let local = self.unique_local(format!("baFloatText{}", call.hir_id.local_id.as_u32()));
        let result = format!("std.Result<{number}, {error}>");
        let reason = format!("if {local}.is_empty() {{ {kind}.Empty }} else {{ {kind}.Invalid }}");
        Ok(Some(block(&[
            format!("let {local}: str = {source}"),
            format!("match {helper}({local}) {{ .Some(value) => {result}.Ok(value), .None => {result}.Err({error} {{ kind: {reason} }}) }}"),
        ])))
    }

    // str::parse as an Option when the error payload is discarded.
    pub(super) fn parse_number(
        &mut self,
        call: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let text = match call.kind {
            E::MethodCall(_, text, [], _)
                if self
                    .check
                    .type_dependent_def_id(call.hir_id)
                    .is_some_and(|id| self.str_method(id, "parse")) =>
            {
                text
            }
            E::Call(fun, [text])
                if matches!(fun.kind, E::Path(_))
                    && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.def_kind(id) == hir::def::DefKind::AssocFn
                    && (self.str_method(id, "parse")
                        || self.tcx.item_name(id).as_str() == "from_str") =>
            {
                text
            }
            _ => return Ok(None),
        };
        let Some((number, _)) = result_parts(self.tcx, self.check.expr_ty(call)) else {
            return Ok(None);
        };
        if let E::Call(fun, [_]) = call.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.item_name(id).as_str() == "from_str"
        {
            let exact_trait = |tr: DefId| {
                !tr.is_local() && self.tcx.crate_name(tr.krate).as_str() == "core" && matches!(
                    self.tcx.def_path_str(tr).as_str(),
                    "core::str::FromStr" | "core::str::traits::FromStr" | "std::str::FromStr"
                )
            };
            let exact_from_str = self.tcx.trait_of_assoc(id).is_some_and(&exact_trait)
                || self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                    matches!(self.tcx.def_kind(imp), DefKind::Impl { of_trait: true }) && {
                        let tr = self
                            .tcx
                            .impl_trait_ref(imp)
                            .instantiate_identity()
                            .skip_normalization();
                        exact_trait(tr.def_id)
                            && tr.self_ty() == number
                            && self.tcx.crate_name(imp.krate).as_str() == "core"
                    }
                });
            if !exact_from_str {
                return Ok(None);
            }
        }
        if let Some(helper) = self.float_parser(number) {
            return Ok(Some(format!("{helper}({})", self.expr(text)?)));
        }
        if wide_int(number) {
            self.helper("baParseWide");
            let signed = number.is_signed();
            return Ok(Some(format!("baParseWide({}, {signed})", self.expr(text)?)));
        }
        if !number.is_integral() {
            return Ok(None);
        }
        let signed = number.is_signed();
        let helper = if signed {
            "baParseSigned"
        } else {
            "baParseUnsigned"
        };
        self.helper(helper);
        let bits = number.int_size_and_signed(self.tcx).0.bits() as u32;
        let max = u64::MAX >> (64 - bits + signed as u32);
        let number = self.ty(number)?;
        let wide = if signed { "i64" } else { "u64" };
        let call = format!("{helper}({}, {max})", self.expr(text)?);
        Ok(Some(if number == wide {
            call
        } else {
            format!(
                "(match {call} {{ .Some(baValue) => Option<{number}>.Some(baValue.to_{number}()), .None => Option<{number}>.None }})"
            )
        }))
    }

    fn io_error_from_kind(&self, e: &'tcx Expr<'tcx>, kind: &str) -> String {
        let local = self.unique_local(format!("baIoKind{}", e.hir_id.local_id.as_u32()));
        crate::lower::block(&[
            format!("let {local}: BaIoErrorKind = {kind}"),
            format!("BaIoError {{ kind: {local}, message: baIoErrorKindMessage({local}) }}"),
        ])
    }

    // std::str::from_utf8(bytes) collapses to an Option in positions where
    // the error payload is either dropped or proven unread. The malformed
    // case is still observable as failure, unlike the replacement text of
    // from_utf8_lossy.
    pub(super) fn utf8_text(&mut self, call: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let E::Call(fun, [bytes]) = call.kind else {
            return Ok(None);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        if id.is_local()
            || !matches!(
                self.tcx.def_path_str(id).as_str(),
                "core::str::from_utf8" | "std::str::from_utf8"
            )
        {
            return Ok(None);
        }
        let Some((payload, _)) = result_parts(self.tcx, self.check.expr_ty(call)) else {
            return Ok(None);
        };
        if !payload.peel_refs().is_str() {
            return Ok(None);
        }
        let input = self.check.expr_ty(bytes).peel_refs();
        if !matches!(input.kind(), ty::Slice(element) | ty::Array(element, _)
            if *element == self.tcx.types.u8)
        {
            return Ok(None);
        }
        self.with_callee(fun, |lower| {
            let input = lower.expr(bytes)?;
            Ok(format!(
                "match (try std.text.from_utf8_slice({input})) {{ .Ok(baUtf8Text) => Option<str>.Some(baUtf8Text), .Err(_) => Option<str>.None }}"
            ))
        })
        .map(Some)
    }

    // u64::from_str_radix(text, radix) and kin collapse to the same Option
    // shape as parse(): error detail is never observable in Blood.
    pub(super) fn parse_radix(&mut self, call: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        let E::Call(fun, [text, radix]) = call.kind else {
            return Ok(None);
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return Ok(None);
        };
        if self.tcx.item_name(id).as_str() != "from_str_radix" {
            return Ok(None);
        }
        let Some(integer) = self.integer_impl(id) else {
            return Ok(None);
        };
        if wide_int(integer) {
            return Ok(None);
        }
        let radix_ty = self.check.expr_ty(radix);
        if !radix_ty.is_integral() || wide_int(radix_ty) {
            return Ok(None);
        }
        let signed = integer.is_signed();
        let helper = if signed {
            "baParseRadixSigned"
        } else {
            "baParseRadixUnsigned"
        };
        self.helper(helper);
        let number = self.ty(integer)?;
        let wide = if signed { "i64" } else { "u64" };
        let bits: u32 = number[1..].parse().map_err(|_| "integer width")?;
        let max = u64::MAX >> (64 - bits + signed as u32);
        // Rust evaluates text before radix; the blood helper arguments keep
        // the same order. Narrow radix to the helper width after evaluation.
        let radix_wide = if signed { "i64" } else { "u64" };
        let radix_ty_str = self.ty(radix_ty)?;
        // A bare literal radix is untyped in Blood: bind it with the Rust
        // parameter type first, then widen in the helper call.
        // Arguments evaluate in Rust order: text first, then radix.
        let suffix = call.hir_id.local_id.as_u32();
        let text_local = format!("baRadixText{suffix}");
        let radix_local = format!("baRadix{suffix}");
        let radix_wide_expr = if radix_ty_str == radix_wide {
            radix_local.clone()
        } else {
            format!("({radix_local}).to_{radix_wide}()")
        };
        let inner = format!("{helper}({text_local}, {radix_wide_expr}, {max})");
        let inner = if number == wide {
            inner
        } else {
            format!(
                "(match {inner} {{ .Some(baValue) => Option<{number}>.Some(baValue.to_{number}()), .None => Option<{number}>.None }})"
            )
        };
        let text_ty_str = self.ty(self.check.expr_ty(text))?;
        self.with_callee(fun, |lower| {
            Ok(block(&[
                format!("let {text_local}: {text_ty_str} = {}", lower.expr(text)?),
                format!("let {radix_local}: {radix_ty_str} = {}", lower.expr(radix)?),
                format!("assert {radix_local} >= 2 && {radix_local} <= 36"),
                inner,
            ]))
        })
        .map(Some)
    }

    // Share the receiver and index evaluation between method syntax and
    // Vec::method(&mut place, index). Only owned rvalues can use a temporary.
    fn vec_index_edit(
        &mut self,
        e: &'tcx Expr<'tcx>,
        id: DefId,
        receiver: &'tcx Expr<'tcx>,
        index: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let name = tcx.item_name(id);
        let name = name.as_str();
        if !matches!(name, "swap_remove" | "truncate" | "split_off")
            || id.is_local()
            || tcx.crate_name(id.krate).as_str() != "alloc"
            || tcx.trait_of_assoc(id).is_some()
        {
            return Ok(None);
        }
        let receiver = receiver.peel_borrows();
        let ty = self.check.expr_ty(receiver);
        // Only the existing truncate method emulation accepts deques.
        if (name != "truncate" || matches!(e.kind, E::Call(..)))
            && !ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|d| tcx.is_diagnostic_item(sym::Vec, d.did()))
        {
            return Ok(None);
        }
        let n = e.hir_id.local_id.as_u32();
        let mut lines = Vec::new();
        let place = self.vector_edit_place(receiver, &mut lines)?;
        let at = self.unique_local(format!("baAt{n}"));
        lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
        if name == "truncate" {
            lines.push(self.truncate_vec(n, &place, &at));
            return Ok(Some(block(&lines)));
        }
        if name == "split_off" {
            let output = self.check.expr_ty(e);
            if self.program.types.borrowed(output) {
                return Err("split_off of borrowed elements".into());
            }
            let tail = self.unique_local(format!("baTail{n}"));
            lines.push(format!("assert {at} <= {place}.len()"));
            let (storage, result) = if let Some(node) = self.packed_field(receiver)
                && !self.loan_receivers.contains_key(&receiver.hir_id)
            {
                let item = self.tree_item(node)?;
                let open = &self.program.types.tree(node).unwrap().open;
                (
                    crate::types::VectorTree::storage(&item),
                    format!("{open}<{item}>(mut {tail})"),
                )
            } else {
                (self.ty(output)?, tail.clone())
            };
            lines.push(format!("let {tail}: {storage} = []"));
            lines.push(self.move_vec_tail(n, &place, &tail, &at));
            lines.push(format!("{tail}.reverse()"));
            lines.push(result);
            return Ok(Some(block(&lines)));
        }
        // Swap with the last element, then move out the old value. Check
        // first so an empty vector cannot underflow when computing the end.
        let len = self.unique_local(format!("baLen{n}"));
        lines.push(format!("let {len}: u64 = {place}.len()"));
        lines.push(format!("assert {at} < {len}"));
        lines.push(format!("{place}.swap({at}, {len} - 1)"));
        lines.push(Self::pop_nonempty(&place));
        Ok(Some(block(&lines)))
    }

    pub(super) fn pop_nonempty(place: &str) -> String {
        format!("match (try {place}.pop()) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}")
    }

    fn truncate_vec(&mut self, n: u32, place: &str, keep: &str) -> String {
        let gone = self.unique_local(format!("baGone{n}"));
        format!("while {place}.len() > {keep} {{ let {gone}: bool = (try {place}.pop()).is_ok() }}")
    }

    // The external type emitted for alloc's BinaryHeap retains its data
    // vector. Admit only ordering built from rustc's structural primitive,
    // tuple, and Reverse implementations. A top-level user ordering is
    // admitted only when rustc resolves every relational operator used by
    // alloc to the default methods forwarding to the translated partial_cmp.
    fn structural_heap_order(&self, ty: Ty<'tcx>) -> bool {
        self.structural_heap_order_at(ty, true)
    }

    fn structural_heap_order_at(&self, ty: Ty<'tcx>, top: bool) -> bool {
        match ty.kind() {
            ty::Int(_) | ty::Uint(_) | ty::Bool | ty::Char => !wide_int(ty),
            ty::Param(param) => {
                self.program.functions[&self.key].ordered.contains(&param.index)
                    && self.program.functions[&self.key].copies.contains(&param.index)
            }
            ty::Ref(_, inner, hir::Mutability::Not)
                if self.program.types.snapshot_cloneable_data(*inner) =>
            {
                self.structural_heap_order_at(*inner, top)
            }
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.structural_heap_order_at(field, false)),
            ty::Adt(..) => {
                if let Some(inner) = self.heap_reverse_element(ty) {
                    // Reverse swaps the operands of every ordering method.
                    // That remains exact for the structural primitive/tuple
                    // orderings above, but a user implementation can observe
                    // the operand positions even when it satisfies Ord.
                    self.heap_custom_order(inner).is_none()
                        && self.structural_heap_order_at(inner, top)
                } else {
                    top && self.heap_custom_order(ty).is_some()
                }
            }
            _ => false,
        }
    }

    // A user-defined ordering is exact at the top level of a heap element:
    // alloc's hole algorithm evaluates each `<=`, `>=` or `<` once at the
    // comparison points reproduced below. Trait methods overridden beyond
    // `partial_cmp` would change those operators, so they remain outside
    // this structural representation. Tuple composition is also excluded:
    // its single lexicographic partial_cmp cannot be decomposed into the
    // independent equality/greater tests used for primitive leaves without
    // changing effect and failure ordering.
    fn heap_custom_order(&self, element: Ty<'tcx>) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        let ty::Adt(def, _) = element.kind() else { return None };
        if !def.did().is_local()
            || self.heap_reverse_element(element).is_some()
            || !self.program.types.snapshot_cloneable_data(element)
        {
            return None;
        }
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::PartialOrd)?;
        let items = tcx.associated_items(tr);
        let partial = items
            .in_definition_order()
            .find(|item| item.name().as_str() == "partial_cmp")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let site = tcx.mk_args(&[element.into(), element.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, partial.def_id, site).ok()??;
        if !instance.def_id().is_local() {
            return None;
        }
        for name in ["lt", "le", "gt", "ge"] {
            let item = items
                .in_definition_order()
                .find(|assoc| assoc.name().as_str() == name)?;
            let resolved = ty::Instance::try_resolve(tcx, env, item.def_id, site).ok()??;
            if resolved.def_id() != item.def_id {
                return None;
            }
        }
        Some((instance.def_id(), instance.args))
    }

    fn structural_heap(&self, ty: Ty<'tcx>) -> bool {
        matches!(ty.kind(), ty::Adt(def, args)
            if !def.did().is_local()
                && self.tcx.crate_name(def.did().krate).as_str() == "alloc"
                && self.tcx.def_path_str(def.did()) == "std::collections::BinaryHeap"
                && self.program.types.global_allocator(args)
                && self.structural_heap_order(args.type_at(0)))
    }

    // Invoke the resolved `partial_cmp` implementation once and turn its
    // optional ordering into the boolean operators used by alloc's heap.
    // `None` is false for every relational operator in Rust's default
    // PartialOrd methods; the sentinel below preserves that exactly.
    fn heap_custom_relation(
        &mut self,
        left: &str,
        element: Ty<'tcx>,
        right: &str,
        inverted: bool,
        relation: &str,
    ) -> Option<String> {
        if inverted {
            return None;
        }
        let (target, args) = self.heap_custom_order(element)?;
        let key = Key::original(target);
        let function = self.program.functions.get(&key)?;
        if function.todo.is_some()
            || function.params.len() != 2
            || !function.owned.is_empty()
            || !function.effects.mutable.is_empty()
            || !function.effects.needs.is_empty()
            || !function.effects.fails.is_empty()
            || function.loan_projection.is_some()
            || function.state_input
            || function.state_mut
            || function.state_output
            || function.error.is_some()
            || function.caller_context.is_some()
            || function.byte_cursor_input.is_some()
            || function.static_object.is_some()
            || !function.output.starts_with("Option<Ext_std__cmp__Ordering")
        {
            return None;
        }
        let count = self.tcx.generics_of(target).count();
        if args.len() != count || args.iter().any(|arg| arg.as_type().is_none()) {
            return None;
        }
        let mut rendered = Vec::new();
        for arg in args {
            rendered.push(self.ty(arg.as_type()?).ok()?);
        }
        if rendered.len() != function.generics.len() {
            return None;
        }
        let suffix = if rendered.is_empty() {
            String::new()
        } else {
            format!("<{}>", rendered.join(", "))
        };
        let name = function.name.clone();
        self.calls.push(Call {
            target: key,
            handles_error: false,
            origins: vec![None, None],
        });
        let call = format!("{name}{suffix}({left}, {right})");
        let ordering = format!(
            "(match {call} {{ .Some(baHeapOrdering) => (match baHeapOrdering {{ .Less => (-1i8), .Equal => (0i8), .Greater => (1i8) }}), _ => (2i8) }})"
        );
        let operator = match relation {
            "eq" => "==",
            "lt" => "<",
            "le" => "<=",
            "gt" => ">",
            "ge" => ">=",
            _ => return None,
        };
        Some(format!("({ordering}) {operator} 0i8"))
    }

    fn heap_reverse_element<'a>(&self, ty: Ty<'a>) -> Option<Ty<'a>> {
        if let ty::Adt(def, args) = ty.kind()
            && !def.did().is_local()
            && self.tcx.crate_name(def.did().krate).as_str() == "core"
            && matches!(self.tcx.def_path_str(def.did()).as_str(), "core::cmp::Reverse" | "std::cmp::Reverse")
            && args.len() == 1
        {
            Some(args.type_at(0))
        } else {
            None
        }
    }

    fn heap_order_access(&self, base: &str, ty: Ty<'tcx>, inverted: bool) -> (String, Ty<'tcx>, bool) {
        let mut base = base.to_owned();
        let mut ty = ty;
        let mut inverted = inverted;
        while let Some(inner) = self.heap_reverse_element(ty) {
            base = format!("({base}).field0");
            ty = inner;
            inverted = !inverted;
        }
        (base, ty, inverted)
    }

    fn heap_tuple_access(&self, base: &str, index: usize, len: usize) -> String {
        if len == 1 {
            format!("({base}).field0")
        } else {
            format!("({base}).{index}")
        }
    }

    fn heap_eq(&mut self, left: &str, ty: Ty<'tcx>, right: &str, inverted: bool) -> Option<String> {
        let original = ty;
        let (left, ty, inverted) = self.heap_order_access(left, original, inverted);
        let (right, _, _) = self.heap_order_access(right, original, inverted);
        match ty.kind() {
            ty::Int(_) | ty::Uint(_) | ty::Bool | ty::Char if !wide_int(ty) => {
                Some(format!("{left} == {right}"))
            }
            ty::Param(_) => Some(format!("{left} == {right}")),
            ty::Ref(_, inner, hir::Mutability::Not)
                if self.program.types.snapshot_cloneable_data(*inner) =>
            {
                self.heap_eq(&left, *inner, &right, inverted)
            }
            _ if self.heap_custom_order(ty).is_some() => {
                self.heap_custom_relation(&left, ty, &right, inverted, "eq")
            }
            ty::Tuple(fields) => {
                let mut tests = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    tests.push(self.heap_eq(
                        &self.heap_tuple_access(&left, index, fields.len()),
                        field,
                        &self.heap_tuple_access(&right, index, fields.len()),
                        inverted,
                    )?);
                }
                Some(if tests.is_empty() { "true".into() } else { tests.join(" && ") })
            }
            _ => None,
        }
    }

    fn heap_gt(&mut self, left: &str, ty: Ty<'tcx>, right: &str, inverted: bool) -> Option<String> {
        let original = ty;
        let (left, ty, inverted) = self.heap_order_access(left, original, inverted);
        let (right, _, _) = self.heap_order_access(right, original, inverted);
        match ty.kind() {
            ty::Int(_) | ty::Uint(_) | ty::Bool | ty::Char if !wide_int(ty) => {
                Some(format!("{left} {} {right}", if inverted { "<" } else { ">" }))
            }
            ty::Param(_) => Some(format!("{left} {} {right}", if inverted { "<" } else { ">" })),
            ty::Ref(_, inner, hir::Mutability::Not)
                if self.program.types.snapshot_cloneable_data(*inner) =>
            {
                self.heap_gt(&left, *inner, &right, inverted)
            }
            _ if self.heap_custom_order(ty).is_some() => {
                self.heap_custom_relation(&left, ty, &right, inverted, "gt")
            }
            ty::Tuple(fields) => {
                let mut choices = Vec::new();
                for (index, field) in fields.iter().enumerate() {
                    let mut prefix = Vec::new();
                    for prior in 0..index {
                        prefix.push(self.heap_eq(
                            &self.heap_tuple_access(&left, prior, fields.len()),
                            fields[prior],
                            &self.heap_tuple_access(&right, prior, fields.len()),
                            inverted,
                        )?);
                    }
                    prefix.push(self.heap_gt(
                        &self.heap_tuple_access(&left, index, fields.len()),
                        field,
                        &self.heap_tuple_access(&right, index, fields.len()),
                        inverted,
                    )?);
                    choices.push(format!("({})", prefix.join(" && ")));
                }
                Some(if choices.is_empty() { "false".into() } else { choices.join(" || ") })
            }
            _ => None,
        }
    }

    fn heap_ge(&mut self, left: &str, ty: Ty<'tcx>, right: &str) -> Option<String> {
        let original = ty;
        let (stripped_left, stripped, inverted) = self.heap_order_access(left, original, false);
        let (stripped_right, _, _) = self.heap_order_access(right, original, false);
        if self.heap_custom_order(stripped).is_some() {
            return self.heap_custom_relation(
                &stripped_left,
                stripped,
                &stripped_right,
                inverted,
                "ge",
            );
        }
        let greater = self.heap_gt(left, ty, right, false)?;
        let equal = self.heap_eq(left, ty, right, false)?;
        Some(format!("(({greater}) || ({equal}))"))
    }

    fn heap_le(&mut self, left: &str, ty: Ty<'tcx>, right: &str) -> Option<String> {
        let original = ty;
        let (stripped_left, stripped, inverted) = self.heap_order_access(left, original, false);
        let (stripped_right, _, _) = self.heap_order_access(right, original, false);
        if self.heap_custom_order(stripped).is_some() {
            return self.heap_custom_relation(
                &stripped_left,
                stripped,
                &stripped_right,
                inverted,
                "le",
            );
        }
        let greater = self.heap_gt(right, ty, left, false)?;
        let equal = self.heap_eq(left, ty, right, false)?;
        Some(format!("(({greater}) || ({equal}))"))
    }

    fn heap_lt(&mut self, left: &str, ty: Ty<'tcx>, right: &str) -> Option<String> {
        let original = ty;
        let (stripped_left, stripped, inverted) = self.heap_order_access(left, original, false);
        let (stripped_right, _, _) = self.heap_order_access(right, original, false);
        if self.heap_custom_order(stripped).is_some() {
            return self.heap_custom_relation(
                &stripped_left,
                stripped,
                &stripped_right,
                inverted,
                "lt",
            );
        }
        self.heap_gt(right, ty, left, false)
    }

    // Rebuild an owned vector exactly as alloc's BinaryHeap::from: scan the
    // parents downward and sift each one down. The swaps are a move-for-move
    // representation of std's hole rotation, so semantic-equal distinct values
    // keep the same heap arrangement as Rust.
    fn heap_from_vec(&mut self, e: &'tcx Expr<'tcx>, source: &'tcx Expr<'tcx>) -> Code {
        let heap_ty = self.check.expr_ty(e);
        let ty::Adt(_, heap_args) = heap_ty.kind() else {
            return Err("heap element".into());
        };
        let element = heap_args.type_at(0);
        let source_ty = self.check.expr_ty(source);
        let ty::Adt(source_def, source_args) = source_ty.kind() else {
            return Err("heap source".into());
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, source_def.did())
            || !self.program.types.global_allocator(source_args)
            || source_args.type_at(0) != element
        {
            return Err("heap source".into());
        }
        let input = self.expr(source)?;
        let input_ty = self.ty(source_ty)?;
        let heap = self.ty(heap_ty)?;
        let n = e.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baHeapSource{n}"));
        let result = self.unique_local(format!("baHeap{n}"));
        let at = self.unique_local(format!("baHeapAt{n}"));
        let current = self.unique_local(format!("baHeapCurrent{n}"));
        let child = self.unique_local(format!("baHeapChild{n}"));
        let len = self.unique_local(format!("baHeapLen{n}"));
        let data = format!("{result}.data");
        let sift = block(&[
            format!("let {child} = {current} * 2u64 + 1u64"),
            format!(
                "if {child} + 1u64 < {len} {{\n        if {} {{ {child} += 1u64 }}\n        if {} {{ break }}\n        {data}.swap({current}, {child})\n        {current} = {child}\n    }} else {{\n        if {child} == {len} - 1u64 && {} {{ {data}.swap({current}, {child}) }}\n        break\n    }}",
                self.heap_le(
                    &format!("{data}[{child}]"),
                    element,
                    &format!("{data}[{child} + 1u64]"),
                )
                .ok_or("heap ordering")?,
                self.heap_ge(&format!("{data}[{current}]"), element, &format!("{data}[{child}]"))
                    .ok_or("heap ordering")?,
                self.heap_lt(&format!("{data}[{current}]"), element, &format!("{data}[{child}]"))
                    .ok_or("heap ordering")?
            ),
        ]);
        Ok(block(&[
            format!("let {value}: {input_ty} = {input}"),
            format!("let {result}: {heap} = {heap} {{ data: {value} }}"),
            format!("let {len} = {data}.len()"),
            format!("let {at} = {len} / 2u64"),
            format!(
                "while {at} > 0 {{\n    {at} -= 1u64\n    let {current} = {at}\n    while {current} < {len} / 2u64 {sift}\n}}"
            ),
            result,
        ]))
    }

    fn heap_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Err("heap requires a stable place".into());
        };
        let data = format!("{place}.data");
        let heap_ty = self.check.expr_ty(receiver).peel_refs();
        let ty::Adt(_, heap_args) = heap_ty.kind() else {
            return Err("heap element".into());
        };
        let element = heap_args.type_at(0);
        let n = e.hir_id.local_id.as_u32();
        let at = self.unique_local(format!("baHeapAt{n}"));
        match (name, args) {
            ("len", []) => lines.push(format!("{data}.len()")),
            ("is_empty", []) => lines.push(format!("{data}.len() == 0")),
            ("clear", []) => lines.push(self.truncate_vec(n, &data, "0u64")),
            ("peek", []) => {
                let ty = self.ty(self.check.expr_ty(e))?;
                lines.push(format!("if {data}.len() == 0 {{ {ty}.None }} else {{ {ty}.Some({data}[0]) }}"));
            }
            ("push", [item]) => {
                let value = self.unique_local(format!("baHeapValue{n}"));
                let parent = self.unique_local(format!("baHeapParent{n}"));
                let ty = self.ty(self.check.expr_ty_adjusted(item))?;
                lines.push(format!("let {value}: {ty} = {}", self.expr(item)?));
                // The inserted element follows the sift index after each swap.
                // Compare through the heap so an affine payload moves only once.
                lines.push(format!("let {at} = {data}.len()"));
                lines.push(format!("{data}.push({value})"));
                let sift = block(&[
                    format!("let {parent} = ({at} - 1u64) / 2u64"),
                    format!("if {} {{ break }}", self.heap_le(&format!("{data}[{at}]"), element, &format!("{data}[{parent}]")).ok_or("heap ordering")?),
                    format!("{data}.swap({parent}, {at})"),
                    format!("{at} = {parent}"),
                ]);
                lines.push(format!("while {at} > 0 {sift}"));
            }
            ("pop", []) => {
                let output = self.ty(self.check.expr_ty(e))?;
                let top = self.unique_local(format!("baHeapTop{n}"));
                let child = self.unique_local(format!("baHeapChild{n}"));
                let len = self.unique_local(format!("baHeapRemaining{n}"));
                // pop uses sift_down_to_bottom rather than sift_down: the
                // former tail element first descends behind the larger child
                // without being compared, then sifts back up from the bottom.
                // Comparison-equal but distinguishable elements depend on
                // exactly this two-phase arrangement.
                let descend = block(&[
                    format!("let {child} = {at} * 2u64 + 1u64"),
                    format!(
                        "if {child} + 1u64 < {len} {{\n        if {} {{ {child} += 1u64 }}\n        {data}.swap({at}, {child})\n        {at} = {child}\n    }} else {{\n        if {child} == {len} - 1u64 {{ {data}.swap({at}, {child})\n            {at} = {child}\n        }}\n        break\n    }}",
                        self.heap_le(
                            &format!("{data}[{child}]"),
                            element,
                            &format!("{data}[{child} + 1u64]"),
                        )
                        .ok_or("heap ordering")?,
                    ),
                ]);
                let parent = self.unique_local(format!("baHeapParent{n}"));
                let ascend = block(&[
                    format!("let {parent} = ({at} - 1u64) / 2u64"),
                    format!(
                        "if {} {{ break }}",
                        self.heap_le(&format!("{data}[{at}]"), element, &format!("{data}[{parent}]"))
                            .ok_or("heap ordering")?
                    ),
                    format!("{data}.swap({parent}, {at})"),
                    format!("{at} = {parent}"),
                ]);
                let sift = format!("while {at} < {len} / 2u64 {descend}\nwhile {at} > 0 {ascend}");
                let pop = block(&[
                    format!("let {len} = {data}.len() - 1u64"),
                    format!("if {len} > 0 {{ {data}.swap(0u64, {len}) }}"),
                    format!("let {top} = {}", Self::pop_nonempty(&data)),
                    format!("let {at} = 0u64"),
                    sift,
                    format!("{output}.Some({top})"),
                ]);
                lines.push(format!("if {data}.len() == 0 {{ {output}.None }} else {pop}"));
            }
            _ => return Err(format!("unsupported heap operation {name}")),
        }
        Ok(block(&lines))
    }

    // Rust drops an unused Drain at the semicolon. Compact the suffix in
    // place, then discard the removed values without needing a Drain object.
    fn discard_vec_range(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        range: &'tcx Expr<'tcx>,
    ) -> Code {
        let Some((_, hir::Node::Stmt(stmt))) = self.tcx.hir_parent_iter(e.hir_id).next() else {
            return Err("Vec::drain iterator escapes".into());
        };
        if !matches!(stmt.kind, StmtKind::Semi(_)) {
            return Err("Vec::drain iterator escapes".into());
        }
        let mut lines = Vec::new();
        let place = self.vector_edit_place(receiver, &mut lines)?;
        let (start, end) = self
            .checked_edit_range(&place, range, &mut lines)?
            .ok_or("unsupported Vec::drain bounds")?;
        let n = e.hir_id.local_id.as_u32();
        self.compact_vec_range(n, &place, &start, &end, &mut lines);
        lines.push("()".into());
        Ok(block(&lines))
    }

    fn compact_vec_range(
        &mut self,
        n: u32,
        place: &str,
        start: &str,
        end: &str,
        lines: &mut Vec<String>,
    ) {
        let read = self.unique_local(format!("baRead{n}"));
        let write = self.unique_local(format!("baWrite{n}"));
        lines.push(format!("let {read}: u64 = {end}"));
        lines.push(format!("let {write}: u64 = {start}"));
        let step = block(&[
            format!("{place}.swap({write}, {read})"),
            format!("{write} += 1"),
            format!("{read} += 1"),
        ]);
        let compact = block(&[
            format!("while {read} < {place}.len() {step}"),
            self.truncate_vec(n, place, &write),
        ]);
        lines.push(format!("if {write} < {read} {compact}"));
    }

    fn vec_drain_parts(
        &self,
        source: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, Ty<'tcx>)> {
        let E::MethodCall(_, receiver, [range], _) = source.kind else {
            return None;
        };
        let ty = self.check.expr_ty(receiver).peel_refs();
        if let ty::Adt(def, params) = ty.kind()
            && self.tcx.is_diagnostic_item(sym::Vec, def.did())
            && let Some(id) = self.check.type_dependent_def_id(source.hir_id)
            && self.tcx.item_name(id).as_str() == "drain"
            && self.tcx.crate_name(id.krate).as_str() == "alloc"
            && self.tcx.trait_of_assoc(id).is_none()
        {
            return Some((receiver, range, params.type_at(0)));
        }
        None
    }

    // Scalar items can be copied out in order before compacting the source.
    // Both operations use the same bounds, evaluated only once.
    pub(super) fn collect_scalar_drain(
        &mut self,
        source: &'tcx Expr<'tcx>,
        wrap_some: bool,
    ) -> Result<Option<String>, String> {
        let Some((receiver, range, element)) = self.vec_drain_parts(source) else {
            return Ok(None);
        };
        if !wrap_some && self.range_full(range) {
            return Ok(None);
        }
        if !(element.is_numeric() || element.is_bool() || element.is_char()) || wide_int(element) {
            return Err("partial or mapped drain collection requires scalar elements".into());
        }
        let mut lines = Vec::new();
        let place = self.vector_edit_place(receiver, &mut lines)?;
        let (start, end) = self
            .checked_edit_range(&place, range, &mut lines)?
            .ok_or("unsupported Vec::drain bounds")?;
        let n = source.hir_id.local_id.as_u32();
        let out = self.unique_local(format!("baCollected{n}"));
        let at = self.unique_local(format!("baCollectAt{n}"));
        let ty = self.ty(element)?;
        let item = format!("{place}[{at}]");
        let (ty, item) = if wrap_some {
            (
                format!("Option<{ty}>"),
                format!("Option<{ty}>.Some({item})"),
            )
        } else {
            (ty, item)
        };
        lines.push(format!("let {out}: Vec<{ty}> = []"));
        lines.push(format!("let {at}: u64 = {start}"));
        let step = block(&[format!("{out}.push({item})"), format!("{at} += 1")]);
        lines.push(format!("while {at} < {end} {step}"));
        self.compact_vec_range(n, &place, &start, &end, &mut lines);
        lines.push(out);
        Ok(Some(block(&lines)))
    }

    // A full drain leaves its source empty even on early exit. The exclusive
    // borrow prevents a loop body from observing the source. Return the
    // moved values in reverse order for a pop loop or a single reversal.
    pub(super) fn full_vec_drain(
        &mut self,
        source: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        let Some((receiver, range, element)) = self.vec_drain_parts(source) else {
            return Ok(None);
        };
        if !self.range_full(range) {
            return Ok(None);
        }
        // A full drain moves every element out exactly once. Unlike a
        // partial drain/copying edit it does not need a cloneable or Copy
        // element; it only must not smuggle a non-static reference into
        // Blood's owned representation.
        if self.program.types.borrowed(element) {
            return Err("Vec::drain requires owned data".into());
        }
        let place = self.vector_edit_place(receiver, lines)?;
        let n = source.hir_id.local_id.as_u32();
        let pending = self.unique_local(format!("baDrain{n}"));
        let ty = self.check.expr_ty(receiver).peel_refs();
        lines.push(format!("let {pending}: {} = []", self.ty(ty)?));
        lines.push(self.move_vec_tail(n, &place, &pending, "0"));
        Ok(Some(pending))
    }

    // Pop into the destination in reverse order without cloning the elements.
    fn move_vec_tail(&mut self, n: u32, source: &str, dest: &str, keep: &str) -> String {
        let item = self.unique_local(format!("baMoved{n}"));
        let step = block(&[
            format!("let {item} = {}", Self::pop_nonempty(source)),
            format!("{dest}.push({item})"),
        ]);
        format!("while {source}.len() > {keep} {step}")
    }

    pub(super) fn owned_vector_element(&self, element: Ty<'tcx>) -> bool {
        !self.program.types.borrowed(element)
            && (self.plain_copy_data(element) || self.program.types.cloneable_data(element))
    }

    // A field reached through user DerefMut can select a different vector
    // or run arbitrary code. Only project directly from owned storage.
    fn vector_edit_place(&mut self, receiver: &'tcx Expr<'tcx>, lines: &mut Vec<String>) -> Code {
        let mut base = receiver;
        loop {
            match base.kind {
                E::Field(parent, _) => {
                    if self.check.expr_adjustments(parent).iter().any(|adj| {
                        matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_)))
                    }) {
                        return Err("vector edit through overloaded dereference".into());
                    }
                    base = parent;
                }
                E::Index(parent, ..)
                | E::Unary(UnOp::Deref, parent)
                | E::AddrOf(hir::BorrowKind::Ref, _, parent) => base = parent,
                _ => break,
            }
        }
        // An owned temporary or its direct Vec field can be moved into a
        // local before evaluating the arguments, e.g. parse(s).children.
        let ty = self.check.expr_ty(receiver);
        if matches!(base.kind, E::Call(..) | E::MethodCall(..) | E::Block(..))
            && (base.hir_id == receiver.hir_id
                || matches!(receiver.kind, E::Field(owner, _) if owner.hir_id == base.hir_id))
            && !self.check.expr_ty(base).is_ref()
            && !ty.is_ref()
        {
            let tmp = self.unique_local(format!("baVec{}", receiver.hir_id.local_id.as_u32()));
            lines.push(format!(
                "let {tmp}: {} = {}",
                self.ty(ty)?,
                self.expr(receiver)?
            ));
            return Ok(tmp);
        }
        self.exclusive_place(receiver, lines)?
            .ok_or_else(|| "vector edit receiver".into())
    }

    // The structural marker certifies derived PartialEq only at the outer
    // level. Require primitive fields so no user equality or drop can run.
    fn retain_structural_eq(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, args) = ty.kind() else {
            return false;
        };
        def.did().is_local()
            && (def.is_enum() || def.is_struct())
            && !def.has_dtor(self.tcx)
            && ty.is_structural_eq_shallow(self.tcx)
            && def.all_fields().all(|field| {
                scalar_default(field.ty(self.tcx, args).skip_normalization()).is_some()
            })
    }

    // Rust repairs the unvisited suffix on unwind. Only inline predicates
    // whose operations cannot panic or propagate a Blood failure.
    fn retain_value(&self, e: &'tcx Expr<'tcx>) -> bool {
        use hir::BinOpKind::*;
        let scalar = |x: &Expr<'_>| scalar_default(self.check.expr_ty(x).peel_refs()).is_some();
        if self
            .check
            .expr_adjustments(e)
            .iter()
            .any(|a| matches!(a.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
        {
            return false;
        }
        match e.kind {
            E::Lit(_) | E::Path(_) => true,
            E::Field(base, _) | E::DropTemps(base) | E::Use(base, _) => self.retain_value(base),
            E::Unary(UnOp::Deref, x) => self.check.expr_ty(x).is_ref() && self.retain_value(x),
            E::Unary(UnOp::Not, x) => scalar(x) && self.retain_value(x),
            E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, x) => self.retain_value(x),
            E::Call(fun, args)
                if let E::Path(ref path) = fun.kind
                    && matches!(
                        self.check.qpath_res(path, fun.hir_id),
                        Res::Def(DefKind::Ctor(..), _)
                    )
                    && self.retain_structural_eq(self.check.expr_ty(e)) =>
            {
                args.iter().all(|arg| self.retain_value(arg))
            }
            E::Binary(op, x, y)
                if matches!(op.node, Eq | Ne)
                    && self.check.expr_ty(x) == self.check.expr_ty(y)
                    && self.retain_structural_eq(self.check.expr_ty(x).peel_refs()) =>
            {
                self.retain_value(x) && self.retain_value(y)
            }
            E::Binary(op, x, y) => {
                let total = match op.node {
                    Eq | Ne | Lt | Le | Gt | Ge | And | Or | BitAnd | BitOr | BitXor => true,
                    Rem => {
                        matches!(y.kind, E::Lit(lit) if matches!(lit.node, LitKind::Int(n, _) if n.get() > 0))
                    }
                    _ => false,
                };
                total && scalar(x) && scalar(y) && self.retain_value(x) && self.retain_value(y)
            }
            E::MethodCall(_, recv, args, _) => {
                let Some(id) = self.check.type_dependent_def_id(e.hir_id) else {
                    return false;
                };
                if self.tcx.trait_of_assoc(id).is_some() || !self.retain_value(recv) {
                    return false;
                }
                let ty = self.check.expr_ty(recv).peel_refs();
                let vector = ty
                    .ty_adt_def()
                    .is_some_and(|d| self.tcx.is_diagnostic_item(sym::Vec, d.did()));
                match (self.tcx.item_name(id).as_str(), args) {
                    ("len" | "is_empty", []) => vector,
                    ("wrapping_add" | "wrapping_sub" | "wrapping_mul", [x]) => {
                        ty.is_integral() && self.retain_value(x)
                    }
                    _ => false,
                }
            }
            _ => false,
        }
    }

    // Keep effects in statement order, outside operands that might be
    // duplicated or reordered during expression lowering.
    fn retain_predicate(&self, e: &'tcx Expr<'tcx>) -> bool {
        let E::Block(body, None) = e.kind else {
            return self.retain_value(e);
        };
        for stmt in body.stmts {
            let StmtKind::Semi(effect) = stmt.kind else {
                return false;
            };
            match effect.kind {
                E::Assign(x, y, _)
                    if matches!(x.kind, E::Path(_))
                        && scalar_default(self.check.expr_ty(x)).is_some()
                        && self.retain_value(y) => {}
                E::MethodCall(_, recv, [x], _)
                    if matches!(recv.kind, E::Path(_))
                        && self
                            .check
                            .expr_ty(recv)
                            .peel_refs()
                            .ty_adt_def()
                            .is_some_and(|d| self.tcx.is_diagnostic_item(sym::Vec, d.did()))
                        && self
                            .check
                            .type_dependent_def_id(effect.hir_id)
                            .is_some_and(|id| {
                                self.tcx.item_name(id).as_str() == "push"
                                    && self.tcx.trait_of_assoc(id).is_none()
                            })
                        && scalar_default(self.check.expr_ty(x)).is_some()
                        && self.retain_value(x) => {}
                _ => return false,
            }
        }
        body.expr.is_some_and(|x| self.retain_value(x))
    }

    // Compare with the last retained element. Keep the original bits of
    // equal floats (including signed zero) and retain every NaN.
    fn vec_dedup(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Code {
        if !(element.is_numeric() || element.is_bool() || element.is_char())
            || wide_int(element)
        {
            return Err("Vec::dedup element".into());
        }
        let element_ty = self.ty(element)?;
        let mut lines = Vec::new();
        let place = self.vector_edit_place(receiver, &mut lines)?;
        let n = e.hir_id.local_id.as_u32();
        let [len, read, write, current] = ["baDedupLen", "baDedupRead", "baDedupWrite", "baDedupCurrent"]
            .map(|x| self.unique_local(format!("{x}{n}")));
        let scan = block(&[
            format!("let {current}: {element_ty} = {place}[{read}]"),
            format!(
                "if {current} != {place}[{write} - 1] {{ {place}[{write}] = {current}\n{write} += 1 }}"
            ),
            format!("{read} += 1"),
        ]);
        let truncate = self.truncate_vec(n, &place, &write);
        lines.push(format!("let {len}: u64 = {place}.len()"));
        lines.push(format!(
            "if {len} != 0 {{ let {write}: u64 = 1\nlet {read}: u64 = 1\nwhile {read} < {len} {scan}\n{truncate} }}"
        ));
        Ok(block(&lines))
    }

    fn vec_retain(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Code {
        let E::Closure(closure) = callback.kind else {
            return Err("Vec::retain needs an inline closure".into());
        };
        let root = self.place_root(receiver).ok_or("Vec::retain receiver")?;
        for capture in self.tcx.closure_captures(closure.def_id) {
            let key = capture.get_root_variable();
            if self.aliases.get(&key).copied().unwrap_or(key) == root
                || !capture.is_by_ref() && scalar_default(capture.place.base_ty).is_none()
            {
                return Err("Vec::retain capture".into());
            }
        }
        if self.program.types.vec_into_iter(element) && !self.program.types.borrowed(element) {
            return self.retain_cursors(receiver, callback, closure);
        }
        if !self.program.types.cloneable_data(element) || self.program.types.borrowed(element) {
            return Err("Vec::retain element".into());
        }
        if !self.retain_predicate(self.tcx.hir_body(closure.body).value) {
            return Err("Vec::retain predicate".into());
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Err("Vec::retain receiver".into());
        };
        // Only swap into holes before the cursor. Each original element
        // reaches the predicate once, and the kept prefix stays stable.
        let n = e.hir_id.local_id.as_u32();
        let [at, kept, keep, gone] =
            ["baAt", "baKept", "baKeep", "baGone"].map(|x| self.unique_local(format!("{x}{n}")));
        let predicate = self.closure(callback, &[&format!("{place}[{at}]")], &mut lines)?;
        lines.push(format!("let {at}: u64 = 0"));
        lines.push(format!("let {kept}: u64 = 0"));
        let advance = block(&[
            format!("if {at} != {kept} {{ {place}.swap({at}, {kept}) }}"),
            format!("{kept} += 1"),
        ]);
        let step = block(&[
            format!("let {keep}: bool = {predicate}"),
            format!("if {keep} {advance}"),
            format!("{at} += 1"),
        ]);
        lines.push(format!("while {at} < {place}.len() {step}"));
        lines.push(format!(
            "while {place}.len() > {kept} {{ let {gone}: bool = (try {place}.pop()).is_ok() }}"
        ));
        Ok(block(&lines))
    }

    // Rust may run a key or comparator a different number of times.
    // A shared capture can still write to a Cell, including through a
    // reference stored in the environment of another closure.
    fn read_only_sort_capture(&self, capture: &ty::CapturedPlace<'tcx>) -> bool {
        if !matches!(
            capture.info.capture_kind,
            ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
        ) {
            return false;
        }
        let captured = capture.place.ty().peel_refs();
        // The generic hash callback is lowered as a Blood function value.
        // Its concrete captures are checked at the call site.
        if let ty::Param(param) = captured.kind() {
            return self.program.functions[&self.key]
                .callables
                .contains_key(&param.index);
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        captured.is_freeze(self.tcx, env) && !self.has_interior_borrow(captured)
    }

    // Sort a permutation of precomputed keys, then apply it in place.
    fn sort_by_key(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Code {
        let E::Closure(closure) = callback.kind else {
            return Err("sort key".into());
        };
        let element = match self.check.expr_ty(receiver).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(_, args) => args.type_at(0),
            _ => return Err("sort receiver".into()),
        };
        if !self
            .tcx
            .closure_captures(closure.def_id)
            .iter()
            .all(|c| self.read_only_sort_capture(c))
            || !self.program.types.cloneable_data(element)
        {
            return Err("sort key".into());
        }
        let ty::Closure(_, parts) = self.check.expr_ty(callback).kind() else {
            return Err("sort key".into());
        };
        let key = parts.as_closure().sig().output().skip_binder();
        let (scalar, optional) = match key.kind() {
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), LangItem::Option) => {
                (args.type_at(0), true)
            }
            _ => (key, false),
        };
        let text_key = scalar.peel_refs().is_str()
            || scalar
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String));
        fn copy_key<'a>(key: Ty<'a>, depth: u32) -> bool {
            if depth > 16 {
                return false;
            }
            key.is_integral() && !wide_int(key)
                || key.is_char()
                || matches!(key.kind(), ty::Tuple(fields)
                    if !fields.is_empty() && fields.iter().all(|field| copy_key(field, depth + 1)))
        }
        if !(copy_key(scalar, 0) || text_key) {
            return Err("sort key".into());
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Err("sort receiver".into());
        };
        self.helper(if text_key { "baStableOrderStr" } else { "baStableOrder" });
        self.helper("baApplyOrder");
        let n = e.hir_id.local_id.as_u32();
        let [item, keys, some, order, at] = ["baItem", "baKeys", "baSome", "baOrder", "baAt"]
            .map(|x| self.unique_local(format!("{x}{n}")));
        let mut steps = Vec::new();
        let value = self.closure(callback, &[&item], &mut steps)?;
        if optional {
            steps.push(format!("let {at}: {} = {value}", self.ty(key)?));
            steps.push(format!("{some}.push({at}.is_some())"));
            let default = scalar_default(scalar).ok_or("sort key")?;
            steps.push(format!("{keys}.push({at}.unwrap_or({default}))"));
        } else {
            steps.push(format!("{some}.push(true)"));
            if text_key {
                // The key vector owns immutable text even when Rust compares
                // through a short-lived &str. Copying those bytes is exact.
                steps.push(format!("{keys}.push(({value}).clone())"));
            } else {
                steps.push(format!("{keys}.push({value})"));
            }
        }
        let sorted = block(&[
            format!("let {keys}: Vec<{}> = []", self.ty(scalar)?),
            format!("let {some}: Vec<bool> = []"),
            format!("for {item} in {place} {}", block(&steps)),
            format!(
                "let {order}: Vec<u64> = {}({some}, {keys})",
                if text_key { "baStableOrderStr" } else { "baStableOrder" }
            ),
            format!(
                "baApplyOrder<{}>(mut {place}, mut {order})",
                self.ty(element)?
            ),
        ]);
        // Rust never calls the key function for fewer than two elements.
        lines.push(format!("if {place}.len() > 1 {sorted}"));
        Ok(block(&lines))
    }

    // For a read-only comparator a stable bottom-up merge sort
    // produces exactly Rust's result, because stability and the comparator
    // fully determine the output for any consistent total order. The merge
    // reads the original elements by index until the permutation is complete.
    // A stable permutation also implements an unstable sort if equal keys
    // imply identical values and the comparison is pure and total.
    fn scalar_permutation_cmp(&self, callback: &Expr<'tcx>, element: Ty<'tcx>) -> bool {
        if !(element.is_integral() && !wide_int(element) || element.is_bool() || element.is_char()) {
            return false;
        }
        let E::Closure(closure) = callback.kind else { return false };
        let body = self.tcx.hir_body(closure.body);
        let [a, b] = body.params else { return false };
        let E::MethodCall(_, left, [right], _) = body.value.kind else { return false };
        let Some(method) = self.check.type_dependent_def_id(body.value.hir_id) else {
            return false;
        };
        if self.tcx.item_name(method).as_str() != "cmp"
            || !self.tcx.trait_of_assoc(method)
                .is_some_and(|id| self.tcx.is_diagnostic_item(sym::Ord, id))
        {
            return false;
        }
        let PatKind::Binding(_, first, _, None) = a.pat.kind else { return false };
        let PatKind::Binding(_, second, _, None) = b.pat.kind else { return false };
        let pair = (self.expr_local(left), self.expr_local(right));
        pair == (Some(first), Some(second)) || pair == (Some(second), Some(first))
    }

    // Rust sort may use either Ord::cmp or PartialOrd::lt. Require
    // compiler-generated implementations of both, over scalar Copy fields.
    // Equal keys then have identical values, so stability is unobservable.
    fn derived_record_sort(&self, element: Ty<'tcx>) -> Option<String> {
        let ty::Adt(def, params) = *element.kind() else { return None };
        if !def.is_struct() || !def.did().is_local() || !self.program.types.is_copy(element) {
            return None;
        }
        let tcx = self.tcx;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        for (name, method) in [(sym::Ord, "cmp"), (sym::PartialOrd, "partial_cmp")] {
            let tr = tcx.get_diagnostic_item(name)?;
            let item = tcx.associated_items(tr)
                .in_definition_order()
                .find(|item| item.name().as_str() == method)?;
            let args = if name == sym::Ord {
                tcx.mk_args(&[element.into()])
            } else {
                tcx.mk_args(&[element.into(), element.into()])
            };
            let instance = ty::Instance::try_resolve(tcx, env, item.def_id, args).ok()??;
            if !builtin_derived_impl(tcx, tcx.impl_of_assoc(instance.def_id())?, tr, name) {
                return None;
            }
        }
        let mut comparisons = def.non_enum_variant().fields.iter().map(|field| {
            let ty = field.ty(tcx, params).skip_normalization();
            if !ty.is_integral() || wide_int(ty) {
                return None;
            }
            let field = ident(field.name);
            Some(format!("baLeft.{field}.cmp(baRight.{field})"))
        });
        let mut cmp = comparisons.next()??;
        for next in comparisons {
            cmp.push_str(&format!(".then({})", next?));
        }
        let ty = self.ty(element).ok()?;
        Some(format!("sort_by(|baLeft: {ty}, baRight: {ty}| -> std.Ordering {{ {cmp} }})"))
    }

    fn sort_by(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        callback: &'tcx Expr<'tcx>,
        unstable: bool,
    ) -> Code {
        let element = match self.check.expr_ty(receiver).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => args.type_at(0),
            _ => return Err("sort receiver".into()),
        };
        if unstable && !self.scalar_permutation_cmp(callback, element) {
            return Err("unstable sort comparator".into());
        }
        if !self.program.types.cloneable_data(element) {
            return Err("sort comparator element".into());
        }
        let callback_expr = match callback.kind {
            E::Path(ref path)
                if let Res::Local(key) = self.check.qpath_res(path, callback.hir_id)
                    && let Some(&local) = self.local_closures.get(&key) =>
            {
                local
            }
            _ => callback,
        };
        if let E::Closure(closure) = callback_expr.kind {
            if !self
                .tcx
                .closure_captures(closure.def_id)
                .iter()
                .all(|c| self.read_only_sort_capture(c))
            {
                return Err("sort comparator captures".into());
            }
        } else if !matches!(*self.check.expr_ty(callback_expr).kind(), ty::FnDef(..)) {
            return Err("sort comparator".into());
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Err("sort receiver".into());
        };
        let n = e.hir_id.local_id.as_u32();
        self.helper("baApplyOrder");
        let [
            order,
            width,
            next,
            from,
            left,
            mid,
            right,
            end,
            take,
            at,
            ca,
            cb,
            cmp,
        ] = [
            "baOrder", "baWidth", "baNext", "baFrom", "baLeft", "baMid", "baRight", "baEnd",
            "baTake", "baAt", "baCa", "baCb", "baCmp",
        ]
        .map(|x| self.unique_local(format!("{x}{n}")));
        let mut cmp_steps = Vec::new();
        let compared = self.closure(callback, &[&ca, &cb], &mut cmp_steps)?;
        let setup = if cmp_steps.is_empty() {
            String::new()
        } else {
            format!("{} ", block(&cmp_steps).trim_end())
        };
        let elem_ty = self.ty(element)?;
        let sorted = block(&[
            format!("let {order}: Vec<u64> = []"),
            format!("for {at} in 0..{place}.len() {{ {order}.push({at}) }}"),
            format!("let {width}: u64 = 1"),
            format!(
                "while {width} < {order}.len() {}",
                block(&[
                    format!("let {next}: Vec<u64> = []"),
                    format!("let {from}: u64 = 0"),
                    format!(
                        "while {from} < {order}.len() {}",
                        block(&[
                            format!("let {left}: u64 = {from}"),
                            format!(
                                "let {mid}: u64 = if {from} + {width} < {order}.len() {{ {from} + {width} }} else {{ {order}.len() }}"
                            ),
                            format!("let {right}: u64 = {mid}"),
                            format!(
                                "let {end}: u64 = if {mid} + {width} < {order}.len() {{ {mid} + {width} }} else {{ {order}.len() }}"
                            ),
                            format!(
                                "while {left} < {mid} || {right} < {end} {}",
                                block(&[
                                    format!(
                                        "let {take}: bool = if {left} == {mid} {{ false }} else if {right} == {end} {{ true }} else {}",
                                        block(&[
                                            format!(
                                                "let {ca}: {elem_ty} = {place}[{order}[{left}]].clone()"
                                            ),
                                            format!(
                                                "let {cb}: {elem_ty} = {place}[{order}[{right}]].clone()"
                                            ),
                                            format!("let {cmp} = {setup}{compared}"),
                                            format!(
                                                "match {cmp} {{ .Greater => false, _ => true }}"
                                            ),
                                        ])
                                    ),
                                    format!(
                                        "if {take} {} else {}",
                                        block(&[
                                            format!("{next}.push({order}[{left}])"),
                                            format!("{left} += 1"),
                                        ]),
                                        block(&[
                                            format!("{next}.push({order}[{right}])"),
                                            format!("{right} += 1"),
                                        ])
                                    ),
                                ])
                            ),
                            format!("{from} = {end}"),
                        ])
                    ),
                    format!("{order} = {next}"),
                    format!("{width} = {width} * 2"),
                ])
            ),
            format!("baApplyOrder<{elem_ty}>(mut {place}, mut {order})"),
        ]);
        lines.push(format!("if {place}.len() > 1 {sorted}"));
        lines.push("()".into());
        Ok(block(&lines))
    }

    // A search for a fixed char or string. Closures and char sets differ.
    pub(super) fn text_pattern(&mut self, e: &'tcx Expr<'tcx>) -> Result<Option<String>, String> {
        if let E::Lit(lit) = e.kind
            && let rustc_ast::LitKind::Char(c) = lit.node
        {
            return Ok(Some(format!("\"\\u{{{:x}}}\"", c as u32)));
        }
        if self.check.expr_ty(e).peel_refs().is_str() {
            return self.expr(e).map(Some);
        }
        Ok(None)
    }

    pub(super) fn is_option_unwrap(&self, id: DefId) -> bool {
        self.tcx.item_name(id).as_str() == "unwrap" && self.is_option_method(id)
    }

    pub(super) fn is_option_method(&self, id: DefId) -> bool {
        self.program.types.is_option_method(id)
    }

    fn option_projection(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
    ) -> Code {
        let ty::Adt(def, args) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return Err(format!("Option::{name} receiver"));
        };
        if !self.tcx.is_lang_item(def.did(), LangItem::Option) {
            return Err(format!("Option::{name} receiver"));
        }
        let payload = args.type_at(0);
        if name == "flatten" {
            // Only the outer discriminant is consumed. None introduces no
            // new loan, and an existing shared snapshot keeps its origin.
            let types = &self.program.types;
            if !payload
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::Option))
                || (types.borrowed(payload) && !types.snapshot_borrowed_output(payload))
            {
                return Err("Option::flatten payload".into());
            }
            return self.option_or_value(e, receiver, payload, ".None");
        }
        if name == "unwrap_or_default" {
            return self.option_default(e, receiver, payload);
        }
        if let ty::Adt(buf, _) = payload.kind()
            && crate::types::is_std_path_buf(self.tcx, buf.did())
            && let ty::Adt(_, output) = self.check.expr_ty(e).kind()
        {
            let path = self.ty(output.type_at(0).peel_refs())?;
            let source = self.expr(receiver)?;
            let item = self.unique_local(format!("baPath{}", e.hir_id.local_id.as_u32()));
            return Ok(format!(
                "match {source} {{ .Some({item}) => Option<{path}>.Some({path} {{ encoded: {item}.encoded.clone() }}), .None => Option<{path}>.None }}"
            ));
        }
        // The output type alone cannot identify a built-in Deref. A user
        // implementation returning str or [T] can have observable effects.
        let element = match payload.kind() {
            ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), LangItem::String) => None,
            ty::Ref(_, _, hir::Mutability::Not)
                if self.program.types.snapshot_borrowed_data(payload) =>
            {
                None
            }
            ty::Adt(def, params) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                Some(params.type_at(0))
            }
            ty::Adt(def, params) if def.is_box() => {
                let target = params.type_at(0);
                match target.kind() {
                    ty::Slice(element) => Some(*element),
                    _ if self.ty(payload)? == self.ty(target)?
                        && self.program.types.cloneable_data(target) =>
                    {
                        None
                    }
                    _ => return Err("Option::as_deref box representation".into()),
                }
            }
            // Rc/Arc records admitted by shared_handle_data already have the
            // same immutable value representation as their deref target, and
            // the standard deref itself runs no user code.
            ty::Adt(..) if self.program.types.shared_handle_data(payload) => {
                let Some(target) = self.program.types.shared_handle_target(payload) else {
                    return Err("Option::as_deref shared target".into());
                };
                let ty::Adt(output_def, output_args) = self.check.expr_ty(e).kind() else {
                    return Err("Option::as_deref shared output".into());
                };
                if !self.tcx.is_lang_item(output_def.did(), LangItem::Option) {
                    return Err("Option::as_deref shared output".into());
                }
                let output_target = output_args.type_at(0).peel_refs();
                if output_target != target || self.ty(payload)? != self.ty(output_target)? {
                    return Err("Option::as_deref shared representation".into());
                }
                None
            }
            _ => return Err("Option::as_deref payload".into()),
        };
        if let Some(element) = element {
            if !self.program.types.cloneable_data(element) {
                return Err("Option::as_deref slice element".into());
            }
            // A read parameter ties the slice to the original option.
            // A local copy of the scrutinee would lend a temporary.
            self.helper("baOptionSlice");
            return Ok(format!("baOptionSlice({})", self.expr(receiver)?));
        }
        // String and &str both lower to str. Shared references and erased
        // boxes also have the same representation as their deref targets.
        Ok(format!("({}).clone()", self.expr(receiver)?))
    }

    fn option_default(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        payload: Ty<'tcx>,
    ) -> Code {
        let types = &self.program.types;
        let slice = crate::types::shared_slice(payload);
        if !slice && types.borrowed(payload) && !types.owned_text(payload) {
            return Err("Option::unwrap_or_default borrowed payload".into());
        }
        let default = if crate::types::shared_str(payload) {
            "\"\"".into()
        } else if slice {
            // [] borrows local storage in Blood. Neither returning it nor
            // storing it through a mutable parameter can extend its lifetime.
            if self.slice_view_can_escape()? || !types.snapshot_ref(payload) {
                return Err("Option::unwrap_or_default slice borrow".into());
            }
            "[]".into()
        } else if payload.is_unit() {
            "()".into()
        } else if types.hash_map(payload) {
            "Map.new()".into()
        } else if types.hash_set(payload) {
            "Set.new()".into()
        } else if types.tree_map(payload) {
            "[]".into()
        } else if let Some(method) = self.tcx.get_diagnostic_item(sym::default_fn)
            && let Some(owner) = self.tcx.trait_of_assoc(method)
            && (self.projected_receiver(payload)
                && self.exact_projection_bound(owner, self.tcx.mk_args(&[payload.into()])).is_some()
                || matches!(payload.kind(), ty::Param(_))
                    && self.tcx.type_is_copy_modulo_regions(
                        ty::TypingEnv::post_analysis(self.tcx, self.id),
                        payload,
                    )
                    && self.bound_trait(method, payload).is_some())
        {
            // Default belongs to the payload, not Option. Keep dispatch in
            // the None arm so the implementation only runs on that path.
            let site = self.tcx.mk_args(&[payload.into()]);
            self.call_operation_with_site(e, owner, method, &[], false, Some(site))?
        } else {
            self.derived_default(payload)
                .ok_or("Option::unwrap_or_default custom Default")?
        };
        self.option_or_value(e, receiver, payload, &default)
    }

    fn option_or_value(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        payload: Ty<'tcx>,
        default: &str,
    ) -> Code {
        // Evaluate the receiver once. Only an owned non-Copy option can
        // surrender its payload. The typed binding also fixes literal widths
        // and disambiguates [] between Vec, slice and array.
        let mode = if self.program.types.is_copy(payload) {
            ""
        } else {
            "move "
        };
        let n = e.hir_id.local_id.as_u32();
        let result = self.unique_local(format!("baUnwrapped{n}"));
        let value = self.unique_local(format!("baValue{n}"));
        let ty = self.ty(payload)?;
        let source = self.value(receiver)?;
        Ok(block(&[
            format!(
                "let {result}: {ty} = match {mode}{source} {{ .Some({value}) => {value}, .None => {default} }}"
            ),
            result,
        ]))
    }

    fn option_pair(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        other: &'tcx Expr<'tcx>,
        name: &str,
    ) -> Code {
        let left = self.check.expr_ty(receiver).peel_refs();
        let right = self.check.expr_ty(other);
        let types = &self.program.types;
        // Either payload may be discarded. Exclude observable destructors
        // and loans whose identity must be preserved.
        if !types.owned_text(left) || !types.owned_text(right) {
            return Err(format!("Option::{name} payload"));
        }
        let n = e.hir_id.local_id.as_u32();
        let first = self.unique_local(format!("baFirst{n}"));
        let second = self.unique_local(format!("baSecond{n}"));
        let output = self.ty(self.check.expr_ty(e))?;
        let result = if name == "and" {
            format!("if {first}.is_some() {{ {second} }} else {{ {output}.None }}")
        } else {
            let x = self.unique_local(format!("baLeft{n}"));
            let y = self.unique_local(format!("baRight{n}"));
            let pair = format!("{output}.Some(({x}, {y}))");
            let present =
                format!("match move {second} {{ .Some({y}) => {pair}, .None => {output}.None }}");
            format!("match move {first} {{ .Some({x}) => {present}, .None => {output}.None }}")
        };
        // Both methods evaluate the argument even when the receiver is None.
        Ok(block(&[
            format!(
                "let {first}: {} = {}",
                self.ty(left)?,
                self.value(receiver)?
            ),
            format!("let {second}: {} = {}", self.ty(right)?, self.value(other)?),
            result,
        ]))
    }

    fn snapshot_unwrap_receiver(&self, e: &Expr<'tcx>) -> bool {
        let parent = self.tcx.parent_hir_id(e.hir_id);
        let hir::Node::Expr(parent) = self.tcx.hir_node(parent) else {
            return false;
        };
        matches!(parent.kind, E::MethodCall(_, receiver, ..) if receiver.hir_id == e.hir_id)
    }

    // An ok_or_else error is created only on None and moved straight into
    // Err. The alternative on Some discards the closure, not the error.
    fn option_io_error(&self, error: Ty<'tcx>, arg: &'tcx Expr<'tcx>, lazy: bool) -> bool {
        let tcx = self.tcx;
        let types = &self.program.types;
        let ty::Adt(def, args) = *error.kind() else {
            return false;
        };
        let io = crate::types::is_io_error(tcx, def.did());
        if !io {
            // Other variants of a local error enum may carry plain data,
            // even when the enum as a whole cannot be cloned.
            if !def.is_enum() || def.has_dtor(tcx) {
                return false;
            }
            for field in def.all_fields() {
                let ty = tcx
                    .type_of(field.did)
                    .instantiate(tcx, args)
                    .skip_normalization();
                if !types.owned_text(ty)
                    && !ty
                        .ty_adt_def()
                        .is_some_and(|d| crate::types::is_io_error(tcx, d.did()))
                {
                    return false;
                }
            }
        }
        if lazy {
            return match self.check.expr_ty(arg).kind() {
                ty::FnDef(..) => true,
                ty::Closure(id, _) if id.is_local() => tcx
                    .closure_captures(id.expect_local())
                    .iter()
                    .all(|c| c.is_by_ref() || types.cloneable_data(c.place.ty())),
                _ => false,
            };
        }
        // Eager errors can be discarded on Some. Only accept a fresh
        // variant with plain fields or a supported text-only io constructor.
        // An arbitrary io::Error may own a user-defined destructor.
        let mut value = arg;
        while let E::Block(block, _) = value.kind
            && let Some(tail) = block.expr
        {
            value = tail;
        }
        let E::Call(callee, fields) = value.kind else {
            return false;
        };
        let ty::FnDef(id, _) = *self.check.expr_ty(callee).kind() else {
            return false;
        };
        if io {
            return tcx.def_kind(id) == DefKind::AssocFn
                && tcx.trait_of_assoc(id).is_none()
                && matches!(tcx.item_name(id).as_str(), "new" | "other")
                && tcx.impl_of_assoc(id).is_some_and(|imp| {
                    tcx.type_of(imp)
                        .instantiate_identity()
                        .skip_normalization()
                        .ty_adt_def()
                        == Some(def)
                });
        }
        matches!(tcx.def_kind(id), DefKind::Ctor(..))
            && fields
                .iter()
                .all(|f| types.owned_text(self.check.expr_ty_adjusted(f)))
    }

    // Follow only a single, unconditional constructor expression. A return
    // in an argument or a break to a labelled block could otherwise replace
    // the final value with a different variant carrying a destructor.
    fn inert_constructor_result(&self, key: Key<'tcx>, depth: u32) -> bool {
        let Some(local) = key.id.as_local() else {
            return false;
        };
        if !self.program.functions.contains_key(&key) || depth >= 8 {
            return false;
        }
        let body = self.tcx.hir_body_owned_by(local).value;
        let E::Block(block, None) = body.kind else {
            return false;
        };
        let Some(tail) = block.expr else { return false };
        if !block.stmts.is_empty()
            || result_exits(body).iter().any(|&id| id != body.hir_id && id != tail.hir_id)
        {
            return false;
        }
        Lower::new(self.program, key).drop_inert_expr(tail, depth + 1)
    }

    // Dropping an eagerly evaluated ok_or error in the Some arm must be
    // unobservable. A freshly constructed value is inert when its actual
    // leaves are scalar or statically empty, even if its type parameters
    // could carry values in other instances. Evaluation still happens in
    // the caller; this only proves the final value has no drop glue.
    fn drop_inert_expr(&self, expr: &'tcx Expr<'tcx>, depth: u32) -> bool {
        if depth > 16 {
            return false;
        }
        let ty = self.check.expr_ty_adjusted(expr);
        if ty.is_primitive() || ty.is_str() || ty.is_unit() {
            return true;
        }
        let mut value = expr;
        while let E::DropTemps(inner) | E::Use(inner, _) = value.kind {
            value = inner;
        }
        if let E::Block(block, None) = value.kind
            && let Some(tail) = block.expr
        {
            value = tail;
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        if let Some((payload, _)) = self.opaque_error_conversion(value) {
            return !self.program.types.has_observable_drop(self.check.expr_ty(payload), env);
        }
        match value.kind {
            E::Lit(_) => true,
            E::Path(_) if depth > 0 && !self.program.types.borrowed(ty)
                && !self.program.types.has_observable_drop(ty, env) => true,
            E::Path(ref path) => {
                let Some(id) = self.check.qpath_res(path, value.hir_id).opt_def_id() else {
                    return false;
                };
                self.tcx
                    .is_lang_item(self.tcx.parent(id), crate::LangItem::OptionNone)
                    && matches!(self.check.expr_ty(value).kind(), ty::Adt(def, _)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
            }
            E::MethodCall(_, receiver, [], _)
                if self.check.type_dependent_def_id(value.hir_id)
                    .and_then(|id| self.tcx.trait_of_assoc(id))
                    .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::Into, tr)) =>
            {
                let source = self.check.expr_ty_adjusted(receiver);
                local_from_key(self.tcx, source, self.check.expr_ty(value))
                    .is_some_and(|key| self.inert_constructor_result(key, depth))
            }
            E::Call(callee, fields) => {
                let ty::FnDef(id, args) = *self.check.expr_ty(callee).kind() else {
                    return false;
                };
                if id.is_local() && matches!(self.tcx.def_kind(id), DefKind::Fn | DefKind::AssocFn)
                    && self.tcx.trait_of_assoc(id).is_none()
                {
                    return self.specialization_key(id, args.skip_binder())
                        .is_ok_and(|key| self.inert_constructor_result(key, depth));
                }
                if !matches!(self.tcx.def_kind(id), DefKind::Ctor(..)) {
                    return false;
                }
                let ty::Adt(def, _) = self.check.expr_ty(value).kind() else {
                    return false;
                };
                !def.has_dtor(self.tcx)
                    && fields.iter().all(|field| self.drop_inert_expr(field, depth + 1))
            }
            E::Tup(fields) | E::Array(fields) => {
                fields.iter().all(|field| self.drop_inert_expr(field, depth + 1))
            }
            E::Struct(_, fields, hir::StructTailExpr::None) => {
                let ty::Adt(def, _) = self.check.expr_ty(value).kind() else {
                    return false;
                };
                !def.has_dtor(self.tcx)
                    && fields
                        .iter()
                        .all(|field| self.drop_inert_expr(field.expr, depth + 1))
            }
            _ => false,
        }
    }

    fn exact_option_snapshot(&self, value: Ty<'tcx>) -> Result<bool, String> {
        let types = &self.program.types;
        Ok(types.snapshot_borrowed_output(value)
            && types.cloneable_data(value)
            && types.snapshot_type(value)? == self.ty(value)?)
    }

    fn unwrap_option_call(
        &self,
        expr: &Expr<'tcx>,
        source: &Expr<'tcx>,
        receiver: &str,
        method_receiver: bool,
    ) -> Code {
        let value = self.check.expr_ty(expr);
        // Match the local by reference so a second call can still read it.
        // Only lend a scalar slice directly to a call with an owned result.
        if crate::types::shared_slice(value)
            && let ty::Slice(element) = value.peel_refs().kind()
            && scalar_default(*element).is_some()
            && !wide_int(*element)
            && self.expr_local(source).is_some()
            && self.check.expr_adjustments(source).is_empty()
            && self.check.expr_ty_adjusted(expr) == value
            && let hir::Node::Expr(parent) = self.tcx.hir_node(self.tcx.parent_hir_id(expr.hir_id))
            && let E::MethodCall(_, _, args, _) | E::Call(_, args) = parent.kind
            && args.iter().any(|arg| arg.hir_id == expr.hir_id)
            && !self.program.types.borrowed(self.check.expr_ty(parent))
        {
            return Ok(Self::unwrap_read(receiver));
        }
        // A shared Rust reference may own an entire record in Blood. Read
        // Copy payloads without consuming the Option, and move a mixed
        // payload containing owned fields only when Rust also consumes it.
        // A borrowed Box can be a method receiver without having a
        // standalone snapshot type. Keep that borrowed path available.
        if self.program.types.borrowed(value)
            && matches!(self.exact_option_snapshot(value), Ok(true))
        {
            return Ok(self.match_option_payload(value, receiver));
        }
        if !method_receiver || crate::types::shared_str(value) {
            return self.unwrap_option(value, receiver);
        }
        let value = match value.kind() {
            ty::Ref(_, inner, hir::Mutability::Not)
                if self.program.types.cloneable_data(*inner) =>
            {
                *inner
            }
            _ => value,
        };
        if self.program.types.borrowed(value) || !self.program.types.cloneable_data(value) {
            return Err("non-Copy or borrowed Option payload".into());
        }
        Ok(Self::unwrap_read(receiver))
    }

    fn unwrap_read(receiver: &str) -> String {
        format!("(match {receiver} {{ .Some(payload) => payload, .None => {{ assert false }} }})")
    }

    pub(super) fn unwrap_option(&self, value: Ty<'tcx>, receiver: &str) -> Code {
        if crate::types::shared_str(value) {
            // Rust copies Option<&str>. Keep the original readable and
            // detach the text before the match binding goes out of scope.
            return Ok(format!(
                "(match {receiver} {{ .Some(baValue) => baValue.clone(), .None => {{ assert false }} }})"
            ));
        }
        // A shared borrow of a scalar cannot observe writes, so copy the value.
        let value = match value.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) if scalar_default(*inner).is_some() => *inner,
            _ => value,
        };
        if self.program.types.borrowed(value) {
            return Err("non-Copy or borrowed Option payload".into());
        }
        Ok(self.match_option_payload(value, receiver))
    }

    fn match_option_payload(&self, value: Ty<'tcx>, receiver: &str) -> String {
        // Match evaluates the receiver once. A missing value traps in Blood.
        // An affine payload must move out of an owned receiver; Rust has
        // already rejected moving it out of a shared borrow.
        let (mode, payload) = if !self.program.types.is_copy(value) {
            ("move ", "baValue")
        } else if self.program.types.borrowed(value) {
            ("", "baValue.clone()")
        } else {
            ("", "baValue")
        };
        format!(
            "(match {mode}{receiver} {{ .Some(baValue) => {payload}, .None => {{ assert false }} }})"
        )
    }

    // Reading the sign bit also distinguishes negative zero and signed NaNs.
    fn float_sign(&mut self, ty: Ty<'tcx>, receiver: &'tcx Expr<'tcx>, name: &str) -> Code {
        let sign = match ty.kind() {
            ty::Float(ty::FloatTy::F32) => "2147483648u32",
            ty::Float(ty::FloatTy::F64) => "9223372036854775808u64",
            _ => return Err(format!("unsupported float sign test for {ty}")),
        };
        let op = if name == "is_sign_negative" {
            ">="
        } else {
            "<"
        };
        Ok(format!(
            "(({}).to_bits() {op} {sign})",
            self.expr(receiver)?
        ))
    }

    // IEEE classification by exponent bits: exact for every bit pattern,
    // including signaling NaNs and negative zero, because it inspects the
    // same encoding the hardware operations observe.
    fn float_class(&mut self, ty: Ty<'tcx>, receiver: &'tcx Expr<'tcx>, name: &str) -> Code {
        if matches!(name, "is_sign_negative" | "is_sign_positive") {
            return self.float_sign(ty, receiver, name);
        }
        let (bity, shift, emask, smask) = match ty.kind() {
            ty::Float(ty::FloatTy::F32) => ("u32", 23u32, "255u32", "8388607u32"),
            ty::Float(ty::FloatTy::F64) => ("u64", 52u32, "2047u64", "4503599627370495u64"),
            _ => return Err(format!("unsupported float classification for {ty}")),
        };
        let n = receiver.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baFloatBits{n}"));
        let exponent = format!("((({value} >> {shift})) & {emask})");
        let zero = format!("0{bity}");
        let test = match name {
            "is_nan" => format!("{exponent} == {emask} && ({value} & {smask}) != {zero}"),
            "is_infinite" => format!("{exponent} == {emask} && ({value} & {smask}) == {zero}"),
            "is_finite" => format!("{exponent} != {emask}"),
            "is_zero" => format!("{exponent} == {zero} && ({value} & {smask}) == {zero}"),
            "is_subnormal" => format!("{exponent} == {zero} && ({value} & {smask}) != {zero}"),
            "is_normal" => format!("{exponent} != {zero} && {exponent} != {emask}"),
            _ => return Err(format!("unsupported float classification {name}")),
        };
        Ok(block(&[
            format!("let {value}: {bity} = ({}).to_bits()", self.expr(receiver)?),
            test,
        ]))
    }

    // Match the two non-finite categories without materializing the
    // external FpCategory enum. Check the inherent operation and both
    // constructor identities, including when the variants are imported.
    pub(super) fn finite_partition(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Option<Code> {
        let E::MethodCall(_, receiver, [], _) = head.kind else {
            return None;
        };
        let [special, finite] = arms else { return None };
        let PatKind::Or([a, b]) = special.pat.kind else { return None };
        let tcx = self.tcx;
        let ty = self.check.expr_ty(receiver);
        let id = self.check.type_dependent_def_id(head.hir_id)?;
        if special.guard.is_some()
            || finite.guard.is_some()
            || self.in_closure
            || self.program.functions[&self.key].error_value
            || !self.result_exits.contains(&special.body.hir_id)
            || !self.result_exits.contains(&finite.body.hir_id)
            || !result_parts(tcx, self.check.expr_ty(finite.body))?.0.is_unit()
            || !matches!(finite.pat.kind, PatKind::Wild)
            || !ty.is_floating_point()
            || !self.check.expr_adjustments(receiver).is_empty()
            || id.is_local()
            || tcx.crate_name(id.krate).as_str() != "core"
            || tcx.item_name(id).as_str() != "classify"
            || tcx.trait_of_assoc(id).is_some()
            || tcx.type_of(tcx.impl_of_assoc(id)?)
                .instantiate_identity()
                .skip_normalization() != ty
        {
            return None;
        }
        let category = self.check.expr_ty(head).ty_adt_def()?;
        let variant = |pat: &hir::Pat<'tcx>| {
            let PatKind::Expr(value) = pat.kind else { return None };
            let PatExprKind::Path(ref path) = value.kind else { return None };
            let ctor = self.check.qpath_res(path, value.hir_id).opt_def_id()?;
            category
                .variants()
                .iter()
                .find(|v| v.ctor_def_id() == Some(ctor))
                .map(|v| v.name)
        };
        if !matches!(
            (variant(a)?.as_str(), variant(b)?.as_str()),
            ("Nan", "Infinite") | ("Infinite", "Nan")
        ) {
            return None;
        }
        Some(self.float_class(ty, receiver, "is_finite").and_then(|test| {
            let mut branch = |body: &'tcx Expr<'tcx>| {
                if let E::MethodCall(_, source, [conversion], _) = body.kind
                    && let Some(method) = self.check.type_dependent_def_id(body.hir_id)
                    && tcx.item_name(method).as_str() == "map_err"
                    && let Some(imp) = tcx.impl_of_assoc(method)
                    && matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: false })
                    && let owner = tcx.type_of(imp).instantiate_identity().skip_normalization()
                    && result_parts(tcx, owner).is_some()
                    && result_parts(tcx, self.check.expr_ty(source)).is_some()
                {
                    return self.map_err_block(body, source, conversion);
                }
                self.expr(body)
            };
            let yes = branch(finite.body)?;
            let no = branch(special.body)?;
            Ok(format!("if {test} {{ {yes} }} else {{ {no} }}"))
        }))
    }

    // A tuple constructor used as a callback has no side effects and wraps its
    // single input exactly once. Unlike a general closure it can therefore be
    // inlined directly around the payload variable.
    fn constructor_callback(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        item: &str,
    ) -> Result<Option<String>, String> {
        if !matches!(expr.kind, E::Path(_)) {
            return Ok(None);
        }
        let ty::FnDef(id, generic_args) = *self.check.expr_ty(expr).kind() else {
            return Ok(None);
        };
        if !matches!(self.tcx.def_kind(id), DefKind::Ctor(..)) {
            return Ok(None);
        }
        let sig = self
            .tcx
            .fn_sig(id)
            .instantiate(self.tcx, generic_args.skip_binder())
            .skip_binder();
        if sig.inputs().len() != 1 {
            return Err("constructor callback arity".into());
        }
        let output = sig.output();
        let parent = self.tcx.parent(id);
        if self.tcx.is_lang_item(parent, LangItem::OptionSome)
            || self.tcx.is_lang_item(parent, LangItem::ResultOk)
            || self.tcx.is_lang_item(parent, LangItem::ResultErr)
        {
            let name = self.constructor_ty(output)?;
            let variant = ident(self.tcx.item_name(parent));
            return Ok(Some(format!("{name}.{variant}({item})")));
        }
        self.tuple_constructor(id, output, item).map(Some)
    }

    // Result::map can receive &mut F where F is a stored callable. Reuse
    // its slot and declared FnMut input mode, including higher-ranked &T.
    fn mapped_callback(
        &mut self,
        callback: &'tcx Expr<'tcx>,
        input: Ty<'tcx>,
        payload: &str,
    ) -> Result<Option<String>, String> {
        let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, slot) = callback.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(slot);
        let ty::Param(param) = ty.kind() else { return Ok(None) };
        if self.expr_local(slot).is_none()
            || self.program.functions[&self.key].callables.contains_key(&param.index)
            || !self.check.expr_adjustments(callback).is_empty()
        {
            return Ok(None);
        }
        let tcx = self.tcx;
        for clause in tcx.param_env(self.id).caller_bounds() {
            let Some(bound) = clause.as_trait_clause() else { continue };
            let reference = tcx.instantiate_bound_regions_with_erased(bound).trait_ref;
            if reference.self_ty() != ty { continue; }
            let Some((name, ty::ClosureKind::FnMut, [argument])) =
                crate::program::field_callback::witness(tcx, reference)
                    .map(|(name, kind, inputs)| (name, kind, inputs.as_slice()))
            else { continue };
            if tcx.erase_and_anonymize_regions(input) != tcx.erase_and_anonymize_regions(*argument) {
                continue;
            }
            let receiver = self.expr(slot)?;
            let mode = if input.is_ref() { "" } else { "move " };
            self.propagated_refs.borrow_mut().push(reference);
            return Ok(Some(format!("{name}.invoke(mut {receiver}, {mode}{payload})")));
        }
        Ok(None)
    }

    // The borrowed error from as_ref never escapes a map followed by
    // unwrap_or. For a literal default, eager evaluation has no effects.
    fn borrowed_result_map_default(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        fallback: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, borrowed, [callback], _) = receiver.kind else { return Ok(None) };
        let E::MethodCall(_, source, [], _) = borrowed.kind else { return Ok(None) };
        let core_method = |expr: &Expr<'tcx>, name: &str| {
            self.check.type_dependent_def_id(expr.hir_id).is_some_and(|id| {
                self.tcx.trait_of_assoc(id).is_none()
                    && self.tcx.crate_name(id.krate).as_str() == "core"
                    && self.tcx.item_name(id).as_str() == name
            })
        };
        if !matches!(fallback.kind, E::Lit(_))
            || !self.check.expr_ty(fallback).is_bool()
            || !core_method(receiver, "map")
            || !core_method(borrowed, "as_ref")
            || self.expr_local(source).is_none()
        {
            return Ok(None);
        }
        let Some((ok, _)) = result_parts(self.tcx, self.check.expr_ty(source).peel_refs()) else {
            return Ok(None);
        };
        let Some((input, _)) = result_parts(self.tcx, self.check.expr_ty(borrowed)) else {
            return Ok(None);
        };
        if !matches!(input.kind(), ty::Ref(_, inner, hir::Mutability::Not) if *inner == ok) {
            return Ok(None);
        }
        let payload = self.unique_local("baSuccess".into());
        let Some(body) = self.mapped_callback(callback, input, &payload)? else { return Ok(None) };
        // A non-moving match borrows the payload for the predicate only.
        let source = self.expr(source)?;
        let default = self.expr(fallback)?;
        Ok(Some(format!("match {source} {{ .Ok({payload}) => {body}, .Err(_) => {default} }}")))
    }

    // Combinators over a Result kept as a value. The error payload moves
    // through unchanged for and_then/map (same E); every arm reconstructs
    // the output variant so no borrowing of the subject survives.
    fn result_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let ty = self.check.expr_ty(receiver).peel_refs();
        let output = self.check.expr_ty(e);
        let Some((ok, err)) = result_parts(self.tcx, ty) else {
            return Err("Result combinator receiver".into());
        };
        if let ("unwrap_or", [fallback]) = (name, args)
            && let Some(code) = self.borrowed_result_map_default(receiver, fallback)?
        {
            return Ok(code);
        }
        let types = &self.program.types;
        let borrowed = [ty, output].into_iter().any(|t| types.borrowed(t) && !types.owned_text(t));
        if borrowed {
            // A higher-ranked callback has already materialized the shared
            // success payload. Only transfer it directly into a constructor.
            let ("map", E::Call(fun, _), ty::Ref(_, _, hir::Mutability::Not)) =
                (name, receiver.kind, ok.kind()) else {
                return Err("borrowed Result combinator".into());
            };
            if !matches!(self.check.expr_ty(fun).kind(), ty::Param(param)
                if self.program.functions[&self.key].callables.contains_key(&param.index))
            {
                return Err("borrowed Result combinator".into());
            }
        }
        // The subject is consumed exactly once and every payload is moved into
        // the output arm. No cloneability restriction is needed for affine or
        // opaque associated types; representability is still enforced by the
        // type translations below.
        let n = e.hir_id.local_id.as_u32();
        let subject = self.unique_local(format!("baResultSubj{n}"));
        let payload = self.unique_local(format!("baPayload{n}"));
        let error = self.unique_local(format!("baError{n}"));
        let mut lines = vec![format!(
            "let {subject}: {} = {}",
            self.ty(ty)?,
            self.expr(receiver)?
        )];
        let output_ty = self.ty(output)?;
        let (some, none) = match name {
            "and_then" | "map" => {
                let [arg] = args else {
                    return Err("Result combinator arity".into());
                };
                let body = if let Some(body) = self.constructor_callback(arg, &payload)? {
                    Ok(body)
                } else if borrowed {
                    return Err("borrowed Result combinator".into());
                } else if name == "map"
                    && !ok.is_ref()
                    && let Some(body) = self.mapped_callback(arg, ok, &payload)?
                {
                    Ok(body)
                } else {
                    let previous_cr = self.closure_result_value;
                    self.closure_result_value = true;
                    let body = self.closure(arg, &[&payload], &mut lines);
                    self.closure_result_value = previous_cr;
                    body
                }?;
                let some = if name == "map" {
                    format!(".Ok({body})")
                } else {
                    body
                };
                (some, format!(".Err({error})"))
            }
            "or_else" => {
                let [arg] = args else {
                    return Err("Result combinator arity".into());
                };
                let body = if let Some(body) = self.constructor_callback(arg, &error)? {
                    Ok(body)
                } else {
                    let previous_cr = self.closure_result_value;
                    self.closure_result_value = true;
                    let body = self.closure(arg, &[&error], &mut lines);
                    self.closure_result_value = previous_cr;
                    body
                }?;
                (format!(".Ok({payload})"), body)
            }
            "map_or" => {
                let [default, callback] = args else {
                    return Err("Result map_or arity".into());
                };
                // Rust evaluates the fallback even on success. Restrict the
                // discarded values and callback environment to inert data.
                if !output.is_primitive()
                    || !types.is_copy(ok)
                    || !(types.is_copy(err) || err.ty_adt_def().is_some_and(|d|
                        crate::types::is_time_error(self.tcx, d.did())))
                    || !matches!(callback.kind, E::Closure(c) if self.tcx.closure_captures(c.def_id).is_empty())
                {
                    return Err("Result map_or payload or capture".into());
                }
                let fallback = self.unique_local(format!("baDefault{n}"));
                lines.push(format!("let {fallback}: {output_ty} = {}", self.expr(default)?));
                let body = self.closure(callback, &[&payload], &mut lines)?;
                (body, fallback)
            }
            "unwrap_or" => {
                let [arg] = args else {
                    return Err("Result combinator arity".into());
                };
                let name_d = self.unique_local(format!("baDefault{n}"));
                lines.push(format!("let {name_d}: {output_ty} = {}", self.expr(arg)?));
                (payload.clone(), name_d)
            }
            "unwrap_or_else" => {
                let [arg] = args else {
                    return Err("Result combinator arity".into());
                };
                let previous_cr = self.closure_result_value;
                self.closure_result_value = true;
                let body = self.closure(arg, &[&error], &mut lines);
                self.closure_result_value = previous_cr;
                let body = body?;
                (payload.clone(), body)
            }
            _ => return Err(format!("unsupported Result combinator {name}")),
        };
        let result = self.unique_local(format!("baResultOut{n}"));
        lines.push(format!(
            "let {result}: {output_ty} = match {subject} {{ .Ok({payload}) => {some}, .Err({error}) => {none} }}"
        ));
        lines.push(result);
        self.std_results.insert(e.hir_id);
        Ok(block(&lines))
    }

    // A mixed tuple or nested Option can contain shared references if the
    // owned snapshot has the same layout. Slices would require conversion.
    fn composite_option_snapshot(&self, ty: Ty<'tcx>) -> Result<bool, String> {
        let types = &self.program.types;
        if !types.borrowed(ty) || types.snapshot_output(ty) || types.owned_text(ty) {
            return Ok(false);
        }
        if !self.exact_option_snapshot(ty)? {
            return Err("borrowed Option callback".into());
        }
        Ok(true)
    }

    // Snapshot tuple fields before constructing the tuple. Cloning the
    // completed Option would already have moved the original record.
    fn with_option_snapshot(
        &mut self,
        snapshot: bool,
        lower: impl FnOnce(&mut Self) -> Code,
    ) -> Code {
        let previous = self.option_snapshot;
        self.option_snapshot |= snapshot;
        let result = lower(self);
        self.option_snapshot = previous;
        result
    }

    // A Rust Copy place may own non-Copy fields in its Blood representation.
    fn copy_option_place(&self, expr: &'tcx Expr<'tcx>, code: String) -> String {
        if !self.option_snapshot {
            return code;
        }
        let mut expr = match expr.kind {
            E::Closure(closure) => self.tcx.hir_body(closure.body).value,
            _ => expr,
        };
        while let E::Block(block, _) = expr.kind
            && let Some(tail) = block.expr
        {
            expr = tail;
        }
        let ty = self.check.expr_ty_adjusted(expr);
        let types = &self.program.types;
        if self.reads_storage(expr) && types.borrowed(ty) && types.is_copy(ty) {
            format!("({code}).clone()")
        } else {
            code
        }
    }

    fn require_storable(&mut self, ty: Ty<'tcx>) -> Result<(), String> {
        for arg in ty.walk() {
            if let Some(ty) = arg.as_type()
                && matches!(ty.kind(), ty::Param(_) | ty::Alias(..))
            {
                self.storable.insert(self.ty(ty)?);
            }
        }
        Ok(())
    }

    pub(super) fn take_option_place(&mut self, serial: u32, ty: Ty<'tcx>, place: &str) -> Code {
        let taken = self.unique_local(format!("baTaken{serial}"));
        let payload = self.unique_local(format!("baTakePayload{serial}"));
        let option_ty = self.ty(ty)?;
        Ok(block(&[
            format!(
                "let {taken}: {option_ty} = match move {place} {{ .Some({payload}) => {option_ty}.Some({payload}), .None => {option_ty}.None }}"
            ),
            format!("{place} = {option_ty}.None"),
            taken,
        ]))
    }

    fn option_take_callback(&self, arg: &'tcx Expr<'tcx>) -> bool {
        let is_take = |id| self.is_option_method(id) && self.tcx.item_name(id).as_str() == "take";
        match arg.kind {
            E::Path(_) => {
                matches!(self.check.expr_ty(arg).kind(), ty::FnDef(id, _) if is_take(*id))
            }
            E::Closure(closure) => {
                let body = self.tcx.hir_body(closure.body);
                let [param] = body.params else {
                    return false;
                };
                let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = param.pat.kind else {
                    return false;
                };
                let E::MethodCall(_, slot, [], _) = body.value.kind else {
                    return false;
                };
                matches!(slot.kind, E::Path(ref path)
                    if matches!(self.check.qpath_res(path, slot.hir_id), Res::Local(id) if id == key))
                    && self
                        .check
                        .type_dependent_def_id(body.value.hir_id)
                        .is_some_and(is_take)
            }
            _ => false,
        }
    }

    // A sequence snapshot carries no allocation history. Only the first
    // reservation immediately after Vec::new has a known starting capacity.
    fn fresh_vector_reservation(&self, call: &Expr<'tcx>, receiver: &Expr<'tcx>) -> Option<hir::HirId> {
        let key = self.expr_local(receiver)?;
        if !self.directly_propagated_result(call.hir_id) {
            return None;
        }
        let mut parents = self.tcx.hir_parent_iter(call.hir_id).skip(2);
        let (stmt, hir::Node::Stmt(_)) = parents.next()? else { return None };
        let (_, hir::Node::Block(block)) = parents.next()? else { return None };
        let pair = block.stmts.windows(2).find(|pair| pair[1].hir_id == stmt)?;
        let StmtKind::Let(local) = pair[0].kind else { return None };
        let init = local.init?;
        let E::Call(callee, []) = init.kind else { return None };
        let E::Path(ref path) = callee.kind else { return None };
        let fresh = matches!(local.pat.kind, PatKind::Binding(_, id, _, None) if id == key)
            && self.check.expr_adjustments(init).is_empty()
            && matches!(self.check.qpath_res(path, callee.hir_id),
                Res::Def(_, id) if self.inherent_vec_method(id, &["new"]));
        fresh.then_some(key)
    }

    pub(super) fn inherent_vec_method(&self, id: DefId, names: &[&str]) -> bool {
        self.tcx.def_kind(id) == DefKind::AssocFn
            && names.contains(&self.tcx.item_name(id).as_str())
            && self.tcx.trait_of_assoc(id).is_none()
            && self.tcx.impl_of_assoc(id).is_some_and(|imp| {
                self.tcx
                    .type_of(imp)
                    .skip_binder()
                    .ty_adt_def()
                    .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
            })
    }

    // Keep the view rooted in the original element. Matching a cloned
    // Option<Node> and slicing a Vec field would borrow the arm's local.
    fn indexed_vec_slice(
        &mut self,
        arg: &'tcx Expr<'tcx>,
        item: String,
    ) -> Result<Option<String>, String> {
        if let E::Path(_) = arg.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(arg).kind()
            && self.inherent_vec_method(id, &["as_slice"])
        {
            return Ok(Some(format!("{item}[..]")));
        }
        let E::Closure(closure) = arg.kind else {
            return Ok(None);
        };
        let body = self.tcx.hir_body(closure.body);
        if let [param] = body.params
            && let PatKind::Binding(_, key, _, None) = param.pat.kind
            && let E::MethodCall(_, place, [], _) = body.value.kind
            && let Some(id) = self.check.type_dependent_def_id(body.value.hir_id)
            && self.inherent_vec_method(id, &["as_slice"])
            && self
                .check
                .expr_ty(place)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(sym::Vec, def.did()))
        {
            let mut root = place;
            while let E::Field(base, _) = root.kind {
                use ty::adjustment::{Adjust, DerefAdjustKind};
                if self.check.expr_adjustments(base).iter().any(|adjustment| {
                    !matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Builtin))
                }) {
                    return Ok(None);
                }
                root = base;
            }
            if let E::Path(ref path) = root.kind
                && self.check.qpath_res(path, root.hir_id) == Res::Local(key)
            {
                self.bindings.insert(key, item);
                let projection = self.expr(place);
                self.bindings.remove(&key);
                return Ok(Some(format!("{}[..]", projection?)));
            }
        }
        Ok(None)
    }

    fn option_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        arg: &'tcx Expr<'tcx>,
        default: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        let ty = self.check.expr_ty(receiver).peel_refs();
        let output = self.check.expr_ty(e);
        if let Some(code) = self.indexed_cursor(e, receiver, name, arg, default)? {
            return Ok(code);
        }
        // get_mut(i).and_then(Option::take) consumes the loan immediately.
        // Replace the actual slot once, without materializing a mutable reference.
        if name == "and_then"
            && let E::MethodCall(_, target, [index], _) = receiver.kind
            && let Some(get) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.inherent_slice_method(get, &["get_mut"])
            && self.check.expr_ty(index) == self.tcx.types.usize
            && self.option_take_callback(arg)
            && !self.program.types.borrowed(output)
            && self.program.types.cloneable_data(output)
        {
            let element = match self.check.expr_ty(target).peel_refs().kind() {
                ty::Array(t, _) | ty::Slice(t) => *t,
                ty::Adt(def, args) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    args.type_at(0)
                }
                _ => return Err("take receiver".into()),
            };
            let mut lines = Vec::new();
            let Some(source) = self.exclusive_place(target, &mut lines)? else {
                return Err("take receiver place".into());
            };
            if element != output || !lines.is_empty() {
                return Err("take slot projection".into());
            }
            self.require_storable(output)?;
            let at = self.unique_local(format!("baAt{}", e.hir_id.local_id.as_u32()));
            let ty = self.ty(output)?;
            lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
            lines.push(format!(
                "if {at} < {source}.len() {{ std.mem.replace(mut {source}[{at}], {ty}.None) }} else {{ {ty}.None }}"
            ));
            return Ok(block(&lines));
        }
        if name == "map"
            && self.result_exits.contains(&e.hir_id)
            && let Some((target, index)) = self.slice_get(receiver)
            && self.program.types.snapshot_output(output)
            && self.program.types.snapshot_output(ty)
            && let Some(id) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.inherent_slice_method(id, &["get"])
        {
            let n = e.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baSource{n}"));
            let at = self.unique_local(format!("baAt{n}"));
            if let Some(view) = self.indexed_vec_slice(arg, format!("{source}[{at}]"))? {
                let source_ty = self.ty(self.check.expr_ty_adjusted(target))?;
                let option = self.ty(output)?;
                return Ok(block(&[
                    format!("let {source}: {source_ty} = {}", self.expr(target)?),
                    format!("let {at}: u64 = {}", self.expr(index)?),
                    format!(
                        "if {at} < {source}.len() {{ {option}.Some({view}) }} else {{ {option}.None }}"
                    ),
                ]));
            }
        }
        // Keep the recursive box in its owner. The named callback sees the
        // pointee only inside Some, so no Option<&T> snapshot is needed.
        if name == "map"
            && let E::MethodCall(_, source, [], _) = receiver.kind
            && let Some(method) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.is_option_method(method)
            && self.tcx.item_name(method).as_str() == "as_deref"
            && let ty::Adt(option, args) = self.check.expr_ty(source).peel_refs().kind()
            && self.tcx.is_lang_item(option.did(), LangItem::Option)
            && self.program.types.boxed_value(args.type_at(0)).is_some()
            && let E::Path(_) = arg.kind
            && let ty::FnDef(id, params) = *self.check.expr_ty(arg).kind()
            && (id.is_local() || self.program.types.imported_functions.contains(&id))
            && !self.program.types.borrowed(output)
            && self.program.types.cloneable_data(output)
        {
            let source = self.expr(source)?;
            let boxed = self.unique_local(format!("baBox{}", e.hir_id.local_id.as_u32()));
            let body =
                self.callback(id, params.skip_binder(), &[&format!("{boxed}.get()")], true)?;
            let output = self.ty(output)?;
            return Ok(format!(
                "match {source} {{ .Some({boxed}) => {output}.Some({body}), .None => {output}.None }}"
            ));
        }
        // Index the element in place, so its type never needs a copy.
        if matches!(name, "map" | "and_then" | "is_some_and" | "is_none_or")
            && let Some((target, index)) = self.slice_get(receiver)
            && self.plain_copy_data(output)
            && !self.program.types.borrowed(output)
        {
            let n = e.hir_id.local_id.as_u32();
            let at = self.unique_local(format!("baAt{n}"));
            let mut lines = Vec::new();
            let source = self.collection(target, true, &mut lines)?;
            lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
            let body = self.closure(arg, &[&format!("{source}[{at}]")], &mut lines)?;
            let output = self.ty(output)?;
            let (some, none) = match name {
                "map" => (format!("{output}.Some({body})"), format!("{output}.None")),
                "and_then" => (body, format!("{output}.None")),
                "is_none_or" => (body, "true".into()),
                _ => (body, "false".into()),
            };
            lines.push(format!(
                "if {at} < {source}.len() {{ {some} }} else {{ {none} }}"
            ));
            return Ok(block(&lines));
        }
        // A lazy initializer can cache absence as well as a value. Keep both
        // layers in the slot and lend only the inner payload to the mapper.
        if name == "map"
            && let E::MethodCall(_, source, [], _) = receiver.kind
            && let Some(method) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.is_option_method(method)
            && self.tcx.item_name(method).as_str() == "as_ref"
            && let Some((slot, init)) = self.optional_initializer(source)
        {
            return self.map_initialized_option(e, slot, init, arg);
        }
        // Option::as_ref only lends its payload. When map immediately turns
        // that loan into plain Copy data, read the owner directly instead of
        // materializing an owned snapshot of the payload.
        if name == "map"
            && let E::MethodCall(_, source, [], _) = receiver.kind
            && let Some(method) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.is_option_method(method)
            && self.tcx.item_name(method).as_str() == "as_ref"
            && self.plain_copy_data(output)
            && !self.program.types.borrowed(output)
            && let ty::Adt(source_option, source_args) =
                self.check.expr_ty(source).peel_refs().kind()
            && self.tcx.is_lang_item(source_option.did(), LangItem::Option)
            && let ty::Adt(view_option, view_args) = self.check.expr_ty(receiver).kind()
            && self.tcx.is_lang_item(view_option.did(), LangItem::Option)
            && let ty::Ref(_, view_payload, hir::Mutability::Not) =
                view_args.type_at(0).kind()
            && !self.program.types.cloneable_data(source_args.type_at(0))
            && self.tcx.erase_and_anonymize_regions(*view_payload)
                == self
                    .tcx
                    .erase_and_anonymize_regions(source_args.type_at(0))
        {
            let n = e.hir_id.local_id.as_u32();
            let payload = self.unique_local(format!("baPayload{n}"));
            let mut lines = Vec::new();
            let body = self.iterator_callback(arg, &[&payload], &mut lines)?;
            let source = self.expr(source)?;
            let output = self.ty(output)?;
            lines.push(format!(
                "match {source} {{ .Some({payload}) => {output}.Some({body}), .None => {output}.None }}"
            ));
            return Ok(block(&lines));
        }
        let input_snapshot = self.composite_option_snapshot(ty)?;
        let output_snapshot = self.composite_option_snapshot(output)?;
        self.with_option_snapshot(input_snapshot || output_snapshot, |lower| {
            lower.option_callback(e, receiver, name, arg, default)
        })
    }

    fn option_callback(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        arg: &'tcx Expr<'tcx>,
        default: Option<&'tcx Expr<'tcx>>,
    ) -> Code {
        let ty = self.check.expr_ty(receiver).peel_refs();
        let output = self.check.expr_ty(e);
        let copyable = |t: Ty<'tcx>| {
            self.program.types.cloneable_data(t)
                || t.is_primitive()
                || t.is_str()
                || self.program.types.snapshot_output(t)
                || self.program.types.owned_text(t)
        };
        let affine = !(copyable(ty) && copyable(output));
        let n = e.hir_id.local_id.as_u32();
        let subject = self.unique_local(format!("baOption{n}"));
        let payload = self.unique_local(format!("baPayload{n}"));
        let source = self.expr(receiver)?;
        let source = self.copy_option_place(receiver, source);
        let mut lines = vec![format!("let {subject}: {} = {source}", self.ty(ty)?)];
        let default = match default {
            Some(value) if name == "map_or_else" => {
                // Capture the default before the mapper, but run its body
                // only inside None. A callback expression with effects
                // needs its own materialization before the match.
                if !matches!(value.kind, E::Closure(_))
                    || !matches!(arg.kind, E::Closure(_) | E::Path(_))
                    || self.program.types.borrowed(output)
                {
                    return Err("lazy option callback".into());
                }
                let code = self.closure(value, &[], &mut lines)?;
                self.copy_option_place(value, code)
            }
            Some(value) => {
                let name = self.unique_local(format!("baDefault{n}"));
                let code = self.expr(value)?;
                lines.push(format!(
                    "let {name}: {} = {}",
                    self.ty(output)?,
                    self.copy_option_place(value, code)
                ));
                name
            }
            None => "false".into(),
        };
        // Rust evaluates or even for Some. Callback bodies run only inside the Some arm.
        let (some, none) = if name == "or" {
            let fallback = self.unique_local(format!("baFallback{n}"));
            let code = self.expr(arg)?;
            lines.push(format!(
                "let {fallback}: {} = {}",
                self.ty(ty)?,
                self.copy_option_place(arg, code)
            ));
            (
                if affine {
                    format!("{}.Some({payload})", self.ty(ty)?)
                } else {
                    subject.clone()
                },
                fallback,
            )
        } else if matches!(name, "or_else" | "unwrap_or_else") {
            let body = self.closure(arg, &[], &mut lines)?;
            let some = if name == "or_else" {
                if affine {
                    format!("{}.Some({payload})", self.ty(ty)?)
                } else {
                    subject.clone()
                }
            } else {
                payload.clone()
            };
            (some, self.copy_option_place(arg, body))
        } else {
            // A constructor retains its input. Borrowed fields require a
            // lifetime proof before the result can be stored by the caller.
            let body = if !self.program.types.borrowed(ty)
                && !self.program.types.borrowed(output)
                && let Some(body) = self.constructor_callback(arg, &payload)?
            {
                body
            } else if matches!(name, "map_or" | "map_or_else") && !self.program.types.borrowed(output) {
                self.iterator_callback(arg, &[&payload], &mut lines)?
            } else if name == "map"
                && let Some(body) = self.mapped_trait_item(arg, &payload, receiver, output)
            {
                body?
            } else {
                self.iterator_callback(arg, &[&payload], &mut lines)?
            };
            match name {
                "filter" => (
                    if affine {
                        format!(
                            "(if {body} {{ {}.Some(move {payload}) }} else {{ .None }})",
                            self.ty(ty)?
                        )
                    } else {
                        format!("(if {body} {{ {subject} }} else {{ .None }})")
                    },
                    ".None".into(),
                ),
                "is_none_or" => (body, "true".into()),
                "map" => {
                    // Mapping a matched index to a shared record stores an
                    // owned snapshot in Some. Cloning the outer Option at
                    // return would already have moved the borrowed record.
                    let body = if let ty::Adt(_, params) = output.kind()
                        && let ty::Ref(_, inner, hir::Mutability::Not) = params.type_at(0).kind()
                        && inner.is_adt()
                        && self.program.types.snapshot_output(output)
                    {
                        format!("({body}).clone()")
                    } else {
                        self.copy_option_place(arg, body)
                    };
                    (format!("{}.Some({body})", self.ty(output)?), ".None".into())
                }
                "and_then" => (self.copy_option_place(arg, body), ".None".into()),
                _ => (self.copy_option_place(arg, body), default),
            }
        };
        let result = self.unique_local(format!("baResult{n}"));
        lines.push(format!(
            "let {result}: {} = match {move}{subject} {{ .Some({payload}) => {some}, .None => {none} }}",
            self.ty(output)?,
            move = if affine { "move " } else { "" },
        ));
        lines.push(result);
        Ok(block(&lines))
    }

    // A zero-argument getter whose optimized MIR is exactly a copy of one
    // field out of the receiver has no effect beyond that read. This proof is
    // intentionally narrower than general inlining: it is only used to decide
    // that a lazily formatted panic argument is inert.
    fn pure_field_read_method(&self, call: &Expr<'tcx>) -> bool {
        use rustc_middle::mir::{Operand, PlaceElem, Rvalue, StatementKind, TerminatorKind};

        let Some(id) = self.check.type_dependent_def_id(call.hir_id) else {
            return false;
        };
        if self.tcx.trait_of_assoc(id).is_some() {
            return false;
        }
        let (target, _) = self.resolved(id, self.check.node_args(call.hir_id));
        if !self.tcx.is_mir_available(target) {
            return false;
        }
        let body = self.tcx.optimized_mir(target);
        if body.arg_count != 1 || body.basic_blocks.len() != 1 {
            return false;
        }
        let block = body.basic_blocks.iter().next().unwrap();
        let mut field_read = false;
        for statement in &block.statements {
            match &statement.kind {
                StatementKind::StorageLive(_) | StatementKind::StorageDead(_) | StatementKind::Nop => {}
                StatementKind::Assign(assign) => {
                    let (dest, value) = &**assign;
                    if dest.as_local() != Some(rustc_middle::mir::RETURN_PLACE) || field_read {
                        return false;
                    }
                    let Rvalue::Use(Operand::Copy(place), _) = value else {
                        return false;
                    };
                    if place.local.as_usize() != 1 {
                        return false;
                    }
                    match place.projection.as_slice() {
                        [PlaceElem::Deref, PlaceElem::Field(..)] | [PlaceElem::Field(..)] => {
                            field_read = true;
                        }
                        _ => return false,
                    }
                }
                _ => return false,
            }
        }
        field_read && matches!(block.terminator().kind, TerminatorKind::Return)
    }

    // The trap cannot stand in for a call, a mutation or an earlier panic.
    // Check adjustments on every projection to exclude user-defined Deref.
    fn inert_panic_input(&self, value: &Expr<'tcx>) -> bool {
        if !Self::builtin_read(&self.check, value) {
            return false;
        }
        match value.kind {
            E::Lit(_) => true,
            E::Path(path) => matches!(self.check.qpath_res(&path, value.hir_id), Res::Local(_)),
            E::Field(base, _) | E::AddrOf(_, hir::Mutability::Not, base) => {
                self.inert_panic_input(base)
            }
            E::Cast(source, _) => {
                self.check.expr_ty(source).is_numeric()
                    && self.check.expr_ty(value).is_numeric()
                    && self.inert_panic_input(source)
            }
            // Writes to an owned integer local are still emitted, including
            // the overflow check. A write through a reference is observable.
            E::Block(block, None) => {
                block.stmts.iter().all(|stmt| {
                    let StmtKind::Semi(write) = stmt.kind else {
                        return false;
                    };
                    let E::AssignOp(_, place, rhs) = write.kind else {
                        return false;
                    };
                    matches!(place.kind, E::Path(_))
                        && self.check.expr_ty(place).is_integral()
                        && self.check.type_dependent_def_id(write.hir_id).is_none()
                        && self.inert_panic_input(place)
                        && self.inert_panic_input(rhs)
                }) && block.expr.is_some_and(|tail| self.inert_panic_input(tail))
            }
            E::Tup(fields) => fields.iter().all(|field| self.inert_panic_input(field)),
            E::MethodCall(_, receiver, [rhs], _) => {
                self.check.expr_ty(receiver).is_integral()
                    && self.check.type_dependent_def_id(value.hir_id).is_some_and(|id| {
                        self.tcx.crate_name(id.krate).as_str() == "core"
                            && self.tcx.inherent_impl_of_assoc(id).is_some()
                            && matches!(self.tcx.item_name(id).as_str(),
                                "wrapping_add" | "wrapping_sub" | "wrapping_mul")
                    })
                    && self.inert_panic_input(receiver)
                    && self.inert_panic_input(rhs)
            }
            E::MethodCall(_, receiver, [], _) => {
                let standard_len = matches!(self.check.expr_ty(receiver).peel_refs().kind(), ty::Slice(_))
                    && self.check.type_dependent_def_id(value.hir_id).is_some_and(|id| {
                        self.tcx.crate_name(id.krate).as_str() == "core"
                            && self.tcx.inherent_impl_of_assoc(id).is_some()
                            && self.tcx.item_name(id).as_str() == "len"
                    });
                (standard_len || self.pure_field_read_method(value))
                    && self.inert_panic_input(receiver)
            }
            _ => false,
        }
    }

    fn inert_format_data(&self, ty: Ty<'tcx>, debug: bool) -> bool {
        let ty = ty.peel_refs();
        let string = ty
            .ty_adt_def()
            .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String));
        if ty.is_primitive() || ty.is_str() || string {
            return true;
        }
        if let ty::Tuple(fields) = ty.kind() {
            return fields
                .iter()
                .all(|field| self.inert_format_data(field, debug));
        }
        debug && crate::program::inert_debug_format(self.tcx, self.id, ty).is_some()
    }

    // Extract the captured expressions of a panic formatting payload together
    // with the formatting constructor chosen by rustc. The expressions are
    // still lowered before the trap, so effects and an earlier panic in the
    // payload keep Rust's order; only the final formatting implementation has
    // to be inert.
    fn scalar_format_args<'a>(&self, message: &'a Expr<'tcx>) -> Option<Vec<&'a Expr<'tcx>>> {
        let E::Block(args, None) = message.kind else {
            return None;
        };
        let [inputs, constructors] = args.stmts else {
            return None;
        };
        let StmtKind::Let(inputs_local) = inputs.kind else {
            return None;
        };
        let StmtKind::Let(constructors_local) = constructors.kind else {
            return None;
        };
        let tuple = inputs_local.init?;
        let constructor_array = constructors_local.init?;
        let E::Tup(values) = tuple.kind else {
            return None;
        };
        let E::Array(constructor_calls) = constructor_array.kind else {
            return None;
        };
        if values.is_empty() || !values.iter().all(|arg| self.inert_panic_input(arg)) {
            return None;
        }
        let PatKind::Binding(_, inputs_key, _, None) = inputs_local.pat.kind else {
            return None;
        };
        let mut referenced = vec![false; values.len()];
        for constructor_call in constructor_calls {
            let E::Call(constructor, [argument]) = constructor_call.kind else {
                return None;
            };
            let ty::FnDef(constructor_id, constructor_args) =
                *self.check.expr_ty(constructor).kind()
            else {
                return None;
            };
            if self.tcx.crate_name(constructor_id.krate).as_str() != "core" {
                return None;
            }
            let Some(owner) = self.tcx.inherent_impl_of_assoc(constructor_id) else {
                return None;
            };
            let owner_ty = self.tcx.type_of(owner).instantiate_identity().skip_normalization();
            if !owner_ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::FormatArgument))
            {
                return None;
            }
            let debug = match self.tcx.item_name(constructor_id).as_str() {
                "new_display" => false,
                "new_debug" => true,
                _ => return None,
            };
            let Some(formatted) = constructor_args.skip_binder().get(1).and_then(|arg| arg.as_type()) else {
                return None;
            };
            let E::Field(base, field) = argument.kind else {
                return None;
            };
            let E::Path(path) = base.kind else {
                return None;
            };
            if self.check.qpath_res(&path, base.hir_id) != Res::Local(inputs_key) {
                return None;
            }
            let Ok(index) = field.name.as_str().parse::<usize>() else {
                return None;
            };
            if index >= values.len() {
                return None;
            }
            let ty::Ref(_, actual, hir::Mutability::Not) = *self.check.expr_ty(argument).kind()
            else {
                return None;
            };
            if actual != formatted || !self.inert_format_data(formatted, debug) {
                return None;
            }
            referenced[index] = true;
        }
        if referenced.iter().any(|seen| !seen) {
            return None;
        }
        Some(
            values
                .iter()
                .map(|arg| {
                    let mut value = arg;
                    while let E::AddrOf(_, _, inner) = value.kind {
                        value = inner;
                    }
                    value
                })
                .collect(),
        )
    }

    // A mutable method through an owned Box runs on the unique payload while
    // the box is empty. The scoped defer puts the payload back on normal
    // returns and on structured failure propagation, before later code can observe the
    // empty container. Results borrowing from the payload are rejected: their
    // lifetime would extend beyond this scope.
    fn boxed_mut_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        id: DefId,
    ) -> Code {
        if args.is_empty()
            && self.is_option_method(id)
            && self.tcx.item_name(id).as_str() == "take"
        {
            // A take on a binary edge field empties packed rows exactly as
            // the option take empties its place in Rust. The value is
            // materialized through the open helper so downstream consumers
            // keep the ordinary option shape.
            if self.rows_represented_place(receiver)
                && let Some((tree, item)) =
                    self.program.types.branch_rows(self.check.expr_ty(receiver))
                && self.inert_place(receiver)
            {
                let place = self.expr(receiver)?;
                let item_text = self.ty(item)?;
                let rows = self.unique_local(format!("baTakeRows{}", e.hir_id.local_id.as_u32()));
                let open = &tree.open;
                return Ok(block(&[
                    format!("let {rows} = std.mem.replace(mut {place}, [])"),
                    format!("{open}<{item_text}>(mut {rows})"),
                ]));
            }
            return self.boxed_option_field(receiver, None);
        }
        let boxed = self.check.expr_ty(receiver).peel_refs();
        let Some(inner) = self.program.types.boxed_value(boxed) else {
            return Err("mutable Box dereference".into());
        };
        // Matching array types prove the slice lengths equal. Copy the
        // source before replacing the payload so later writes stay private.
        if let ty::Array(element, _) = *inner.kind()
            && let [source] = args
            && self.inherent_slice_method(id, &["copy_from_slice"])
            && self.check.expr_ty(source).peel_refs() == inner
        {
            let place = self.boxed_array_target(receiver, element)?;
            let copy = self.unique_local(format!("baBoxCopy{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[
                format!("let {copy}: {} = ({}).clone()", self.ty(inner)?, self.expr(source)?),
                format!("{place}.set(move {copy})"),
            ]));
        }
        let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
        if !target.is_local() {
            return Err("mutable Box dereference".into());
        }
        let key = self.call_key(target, types)?;
        let Some(function) = self.program.functions.get(&key) else {
            if key.args.is_some() && self.program.functions.contains_key(&Key::original(key.id)) {
                self.request = Some(key);
            }
            return Err(format!("call to {}", self.tcx.def_path_str(key.id)));
        };
        if !function.effects.mutable.contains(&0) {
            return Err("mutable Box dereference".into());
        }
        let output = normalized_signature(self.tcx, key)?.output();
        let borrows = output.walk().any(|arg| {
            arg.as_region()
                .is_some_and(|region| region != self.tcx.lifetimes.re_static)
                || arg.as_type().is_some_and(|ty| {
                    matches!(
                        ty.kind(),
                        ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..) | ty::Param(_)
                    )
                })
        });
        if borrows {
            return Err("mutable Box borrow result".into());
        }
        // A reference-valued argument could provide another path through which
        // a borrow of the extracted payload escapes the scoped writeback.
        // Owned scalar/data arguments cannot extend that lifetime.
        for arg in args {
            let borrowed = self.check.expr_ty_adjusted(arg).walk().any(|part| {
                part.as_region()
                    .is_some_and(|region| region != self.tcx.lifetimes.re_static)
                    || part.as_type().is_some_and(|ty| {
                        matches!(
                            ty.kind(),
                            ty::Ref(..) | ty::Dynamic(..) | ty::Alias(..) | ty::Param(_)
                        )
                    })
            });
            if borrowed {
                return Err("mutable Box borrowed argument".into());
            }
        }
        // Rust's two-phase mutable receiver borrow lets arguments copy the
        // receiver before the reservation is activated. Extracting first
        // would make those reads observe an empty box, so reject overlapping
        // argument trees conservatively.
        if let Some(root) = self.place_root(receiver) {
            for arg in args {
                let mut scan = KeyUseScan {
                    check: &self.check,
                    key: root,
                    found: false,
                };
                intravisit::walk_expr(&mut scan, arg);
                if scan.found {
                    return Err("mutable Box argument overlap".into());
                }
            }
        }

        let mut setup = Vec::new();
        self.suppress_box_copy = true;
        let place = self.exclusive_place(receiver, &mut setup);
        self.suppress_box_copy = false;
        let Some(place) = place? else {
            return Err("mutable Box place".into());
        };
        if !setup.is_empty() {
            return Err("computed mutable Box place".into());
        }

        let serial = e.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baBoxMut{serial}"));
        let inner_ty = self.ty(inner)?;
        let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
        let call = self.invoke_instantiated(key, &all, None, Some(types), Some(&[&value]), None)?;
        let scope = block(&[
            format!("let {value}: {inner_ty} = {place}.take()"),
            format!("defer {place}.set(move {value})"),
            call,
        ]);
        if setup.is_empty() {
            Ok(scope)
        } else {
            let mut lines = setup;
            lines.push(scope);
            Ok(block(&lines))
        }
    }

    /// The unique local `From` conversion from `source` to `target`, when one
    /// exists and translates cleanly. Shared by the `?` conversion path and
    /// the witness-operation error bridge.
    pub(super) fn find_error_conversion(
        &mut self,
        source: Ty<'tcx>,
        target: Ty<'tcx>,
    ) -> Option<(Key<'tcx>, String)> {
        scan_error_conversion(self.tcx, &self.program, source, target)
    }
}

/// The unique local `From` conversion from `source` to `target`, when one
/// exists and translates cleanly. Free of the lowering state so it can run
/// while the operation operand mapping is still borrowed.
pub(super) fn scan_error_conversion<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    program: &crate::program::Program<'tcx>,
    source: Ty<'tcx>,
    target: Ty<'tcx>,
) -> Option<(Key<'tcx>, String)> {
    let key = local_from_key(tcx, source, target)?;
    let function = program.functions.get(&key)?;
    (function.effects.fails.is_empty() && function.effects.needs.is_empty())
        .then(|| (key, function.name.clone()))
}

// Share the exact From selection between Into emission and the proof
// that an eager error can be discarded after a successful lookup.
fn local_from_key<'tcx>(
    tcx: ty::TyCtxt<'tcx>,
    source: Ty<'tcx>,
    target: Ty<'tcx>,
) -> Option<Key<'tcx>> {
    let from = tcx.get_diagnostic_item(sym::From)?;
    let mut matches = Vec::new();
    for imp in tcx.all_impls(from) {
        let tref = tcx
            .impl_trait_ref(imp)
            .instantiate_identity()
            .skip_normalization();
        if tref.has_non_region_param() {
            continue;
        }
        let pair: Vec<_> = tref.args.types().collect();
        if pair.len() == 2
            && tcx.erase_and_anonymize_regions(pair[0])
                == tcx.erase_and_anonymize_regions(target)
            && tcx.erase_and_anonymize_regions(pair[1])
                == tcx.erase_and_anonymize_regions(source)
        {
            matches.push(imp);
        }
    }
    let [imp] = matches[..] else {
        return None;
    };
    let method = tcx
        .associated_items(imp)
        .in_definition_order()
        .find(|item| item.name().as_str() == "from")?;
    if !method.def_id.is_local() {
        return None;
    }
    Some(Key::original(method.def_id))
}


// Substitute exactly-parametric type arguments through the scan's
// outer instantiation. Types nested inside constructors stay
// unsubstituted, which only ever makes the scan more conservative.


impl<'tcx> Lower<'_, 'tcx> {
    // A parse helper preserves success and the number but erases the error
    // payload. Only inline a From body which unconditionally returns a unit
    // variant. A binding pattern can read the input or have drop effects.
    fn constant_error_variant(&self, key: Key<'tcx>, target: Ty<'tcx>) -> Option<String> {
        let local = key.id.as_local()?;
        let body = self.tcx.hir_body_owned_by(local);
        let [param] = body.params else { return None };
        if !matches!(param.pat.kind, PatKind::Wild) {
            return None;
        }
        let expr = strip_trivial_hir(body.value);
        let E::Path(ref path) = expr.kind else { return None };
        let Res::Def(DefKind::Ctor(..), ctor) = self.tcx.typeck(local).qpath_res(path, expr.hir_id) else {
            return None;
        };
        let def = target.ty_adt_def()?;
        let variant = self.tcx.parent(ctor);
        if !def.is_enum() || self.tcx.parent(variant) != def.did() {
            return None;
        }
        let variant = def.variant_with_id(variant);
        variant.fields.is_empty().then(|| ident(variant.name))
    }

    // In parse().map_err(f)?, both f and From receive the actual error.
    // Keep the core parser's first failing byte and build its typed payload
    // only on the error path.
    fn mapped_unsigned_parse(
        &mut self,
        value: &'tcx Expr<'tcx>,
        source: Ty<'tcx>,
        from: &str,
        wrapper: &str,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let E::MethodCall(_, parse, [mapper], _) = value.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, text, [], _) = parse.kind else {
            return Ok(None);
        };
        let Some((number, error)) = result_parts(tcx, self.check.expr_ty(parse)) else {
            return Ok(None);
        };
        let text_ty = self.check.expr_ty(text).peel_refs();
        if !matches!(number.kind(), ty::Uint(_))
            || wide_int(number)
            || !(text_ty.is_str()
                || text_ty.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String)))
            || !self.check.type_dependent_def_id(parse.hir_id)
                .is_some_and(|id| self.str_method(id, "parse"))
        {
            return Ok(None);
        }
        let Some(method) = self.check.type_dependent_def_id(value.hir_id) else {
            return Ok(None);
        };
        if tcx.item_name(method).as_str() != "map_err"
            || tcx.trait_of_assoc(method).is_some()
            || !tcx.impl_of_assoc(method).is_some_and(|imp| {
                result_parts(tcx, tcx.type_of(imp).skip_binder()).is_some()
            })
        {
            return Ok(None);
        }
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if !matches!(mapper.kind, E::Closure(_)) || self.check.expr_ty(mapper).needs_drop(tcx, env) {
            return Ok(None);
        }
        let (error, kind) = self.parse_error_types(error)?;
        let bits = number.int_size_and_signed(tcx).0.bits();
        let max = u64::MAX >> (64 - bits);
        let number = self.ty(number)?;
        let text = self.expr(text)?;
        let suffix = value.hir_id.local_id.as_u32();
        let payload = self.unique_local(format!("baParseOk{suffix}"));
        let reason = self.unique_local(format!("baParseKind{suffix}"));
        let failed = self.unique_local(format!("baParseError{suffix}"));
        let mut lines = vec![format!("let {failed} = {error} {{ kind: {reason} }}")];
        let mapped = self.map_err_conversion(mapper, source, &failed, &mut lines)?;
        lines.push(format!("fail {wrapper} {{ value: {from}({mapped}) }}"));
        let failure = block(&lines);
        let success = if number == "u64" {
            payload.clone()
        } else {
            format!("{payload}.to_{number}()")
        };
        self.helper("baParseUnsignedResult");
        Ok(Some(format!(
            "match baParseUnsignedResult<{kind}>({text}, {max}, {kind}.Empty, {kind}.InvalidDigit, {kind}.PosOverflow) {{ .Ok({payload}) => {success}, .Err({reason}) => {failure} }}"
        )))
    }

    pub(super) fn error_conversion(
        &mut self,
        value: &'tcx Expr<'tcx>,
        source: Ty<'tcx>,
        target: Ty<'tcx>,
    ) -> Result<Option<String>, String> {
        let Some((key, name)) = self.find_error_conversion(source, target) else {
            return Ok(None);
        };
        let wrapper = self.program.functions[&self.key]
            .error
            .clone()
            .ok_or("conversion outside Result function")?;
        let suffix = value.hir_id.local_id.as_u32();
        let cap = self.unique_local(format!("baCvCap{suffix}"));
        let payload = self.unique_local(format!("baCvOk{suffix}"));
        if !self.in_closure
            && !source.needs_drop(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id))
            && let Some(variant) = self.constant_error_variant(key, target)
            && let Some(parsed) = self.parse_number(value)?
        {
            let error = self.ty(target)?;
            return Ok(Some(block(&[
                format!("let {cap} = {parsed}"),
                format!("match {cap} {{ .Some({payload}) => {payload}, .None => fail {wrapper} {{ value: {error}.{variant} }} }}"),
            ])));
        }
        self.calls.push(crate::program::Call {
            target: key,
            handles_error: false,
            origins: vec![None],
        });
        if let E::Call(fun, [error]) = value.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_lang_item(self.tcx.parent(id), LangItem::ResultErr)
        {
            let error = self.expr(error)?;
            return Ok(Some(format!(
                "fail {wrapper} {{ value: {name}({error}) }}"
            )));
        }
        if let Some(code) = self.mapped_unsigned_parse(value, source, &name, &wrapper)? {
            return Ok(Some(code));
        }
        let captured = self.capture_result(value)?;
        let failed = self.unique_local(format!("baCvErr{suffix}"));
        let conversion = format!("{name}({failed})");
        Ok(Some(crate::lower::block(&[
            format!("let {cap} = {captured}"),
            format!(
                "match {cap} {{ .Ok({payload}) => {payload}, .Err({failed}) => fail {wrapper} {{ value: {conversion} }} }}"
            ),
        ])))
    }

    // One conversion step of a map_err chain applied to the operand: a
    // single-field variant constructor, a local function or a closure.
    fn map_err_conversion(
        &mut self,
        conversion: &'tcx Expr<'tcx>,
        converted_ty: Ty<'tcx>,
        operand: &str,
        conversion_lines: &mut Vec<String>,
    ) -> Result<String, String> {
        let tcx = self.tcx;
        // A function path conversion is a plain call of the error payload;
        // the primitive-input restriction of iterator callbacks does not
        // apply to a once-only error conversion.
        let ctor = match *self.check.expr_ty(conversion).kind() {
            ty::FnDef(id, _) if matches!(tcx.def_kind(id), DefKind::Ctor(..)) => Some(id),
            _ => None,
        };
        if let Some(id) = ctor {
            // A tuple variant constructor used as the conversion wraps
            // the payload in the variant, exactly once.
            let variant = tcx.parent(id);
            let enum_id = tcx.parent(variant);
            let fields = match tcx.def_kind(variant) {
                DefKind::Variant => &tcx.adt_def(enum_id).variant_with_id(variant).fields,
                _ => return Err("map_err conversion constructor".into()),
            };
            if fields.len() != 1 {
                return Err("map_err conversion constructor arity".into());
            }
            let enum_ty = self.program.types.blood(converted_ty)?;
            return Ok(format!(
                "{enum_ty}.{} {{ field0: {operand} }}",
                crate::lower::ident(tcx.item_name(variant))
            ));
        }
        if let ty::FnDef(id, _) = *self.check.expr_ty(conversion).kind()
            && id.is_local()
            && tcx.trait_of_assoc(id).is_none()
        {
            let key = Key::original(id);
            let sig = normalized_signature(tcx, key)?;
            if sig.inputs().len() != 1 {
                return Err("map_err conversion arity".into());
            }
            if result_parts(tcx, sig.output()).is_some() {
                return Err("map_err conversion failure".into());
            }
            let function = self
                .program
                .functions
                .get(&key)
                .ok_or("map_err conversion function")?;
            if !function.effects.fails.is_empty() || !function.effects.needs.is_empty() {
                return Err("map_err conversion effects".into());
            }
            let name = function.name.clone();
            self.calls.push(crate::program::Call {
                target: key,
                handles_error: false,
                origins: vec![None],
            });
            return Ok(format!("{name}({operand})"));
        }
        self.closure(conversion, &[&operand], conversion_lines)
    }

    // x.map_err(f) in a propagation position (body tail or operand of ?)
    // captures the receiver and applies the conversion only on the failure
    // path, exactly once, matching Rust's control flow.
    pub(super) fn map_err_block(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        conversion: &'tcx Expr<'tcx>,
    ) -> Code {
        let tcx = self.tcx;
        let Some((_, converted)) = result_parts(tcx, self.check.expr_ty(expr)) else {
            return Err("map_err output".into());
        };
        let ret = crate::program::normalized_signature(tcx, self.key)?.output();
        if result_parts(tcx, ret).map(|pair| tcx.erase_and_anonymize_regions(pair.1))
            != Some(tcx.erase_and_anonymize_regions(converted))
        {
            return Err("implicit error conversion".into());
        }
        let wrapper = self.program.functions[&self.key]
            .error
            .clone()
            .ok_or("map_err outside Result function")?;
        // parse().map_err(f): the parse machinery produces an Option, not a
        // fail channel. The conversion still runs only on the failure path,
        // so the shapes coincide exactly when the conversion never reads the
        // unobservable parse error payload.
        if let Some(parsed) = self
            .parse_number(receiver)?
            .or(self.parse_radix(receiver)?)
            .or(self.utf8_text(receiver)?)
        {
            if let ty::FnDef(..) = *self.check.expr_ty(conversion).kind() {
                return Err("map_err parse fn-path payload".into());
            }
            let marker = format!("baMeParsePayload{}", expr.hir_id.local_id.as_u32());
            let mut lines = Vec::new();
            let conversion_code = self.closure(conversion, &[&marker], &mut lines)?;
            if conversion_code.contains(&marker) || lines.iter().any(|l| l.contains(&marker)) {
                return Err("map_err parse conversion reads the error payload".into());
            }
            let suffix = expr.hir_id.local_id.as_u32();
            let cap = self.unique_local(format!("baMeCap{suffix}"));
            let payload = self.unique_local(format!("baMeOk{suffix}"));
            let mut all = vec![format!("let {cap} = {parsed}")];
            all.extend(lines);
            all.push(format!(
                "match {cap} {{ .Some({payload}) => {payload}, .None => fail {wrapper} {{ value: {conversion_code} }} }}"
            ));
            return Ok(crate::lower::block(&all));
        }
        // Peel chained map_err receivers: base.map_err(f).map_err(g) applies
        // f then g on the failure path alone, so the whole chain is one
        // capture with the conversions composed in application order.
        let mut conversions = vec![(conversion, converted)];
        let mut base = receiver;
        while let E::MethodCall(segment, inner, [inner_conversion], _) = base.kind
            && segment.ident.name.as_str() == "map_err"
            && result_parts(tcx, self.check.expr_ty(inner)).is_some()
        {
            let Some((_, inner_converted)) = result_parts(tcx, self.check.expr_ty(base)) else {
                return Err("map_err chain output".into());
            };
            conversions.push((inner_conversion, inner_converted));
            base = inner;
        }
        conversions.reverse();
        let suffix = expr.hir_id.local_id.as_u32();
        // An integer try_into/try_from feeding the chain has no fail channel:
        // in range it is the conversion, out of range it takes the failure
        // path. The TryFromIntError payload is unobservable, so the first
        // conversion of the chain must not read it.
        let int_conversion_input =
            (|this: &mut Self| -> Result<Option<&'tcx Expr<'tcx>>, String> {
                let Some((payload, _)) = result_parts(tcx, this.check.expr_ty(base)) else {
                    return Ok(None);
                };
                if !payload.is_integral() || crate::types::wide_int(payload) {
                    return Ok(None);
                }
                match base.kind {
                    E::MethodCall(conv, value, [], _)
                        if conv.ident.name.as_str() == "try_into"
                            && this
                                .check
                                .type_dependent_def_id(base.hir_id)
                                .and_then(|callee| tcx.trait_of_assoc(callee))
                                .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryInto, tr)) =>
                    {
                        Ok(Some(value))
                    }
                    E::Call(fun, [value])
                        if matches!(*this.check.expr_ty(fun).kind(), ty::FnDef(callee, _)
                        if tcx
                            .trait_of_assoc(callee)
                            .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryFrom, tr))) =>
                    {
                        Ok(Some(value))
                    }
                    _ => Ok(None),
                }
            })(self)?;
        if let Some(value) = int_conversion_input {
            let Some((payload, _)) = result_parts(tcx, self.check.expr_ty(base)) else {
                return Err("map_err try conversion".into());
            };
            let first = conversions[0].0;
            if matches!(*self.check.expr_ty(first).kind(), ty::FnDef(..)) {
                return Err("map_err try conversion fn-path payload".into());
            }
            let marker = format!("baMeTryPayload{suffix}");
            let mut probe_lines = Vec::new();
            let probe = self.closure(first, &[&marker], &mut probe_lines)?;
            if probe.contains(&marker) || probe_lines.iter().any(|l| l.contains(&marker)) {
                return Err("map_err try conversion reads the error payload".into());
            }
            let source = self.check.expr_ty(value);
            if crate::types::wide_int(source) || !source.is_integral() {
                return Err("map_err try conversion integer".into());
            }
            let source_name = self.ty(source)?;
            let target = self.ty(payload)?;
            let bounds = |ty: Ty<'tcx>| {
                let (size, signed) = ty.int_size_and_signed(tcx);
                if signed {
                    (size.signed_int_min(), size.signed_int_max())
                } else {
                    (0, size.unsigned_int_max() as i128)
                }
            };
            let (min, max) = bounds(source);
            let (lower, upper) = bounds(payload);
            let temp = self.unique_local(format!("baMeTryVal{suffix}"));
            let mut pre = vec![format!("let {temp}: {source_name} = {}", self.expr(value)?)];
            let mut checks = Vec::new();
            if min < lower {
                checks.push(format!("{temp} >= {lower}"));
            }
            if max > upper {
                checks.push(format!("{temp} <= {upper}"));
            }
            let in_range = if checks.is_empty() {
                "true".to_owned()
            } else {
                checks.join(" && ")
            };
            let converted_value = if target == source_name {
                temp.clone()
            } else {
                format!("{temp}.to_{target}()")
            };
            // The failure arm composes the chain on a payload nothing reads.
            let mut arm_lines: Vec<String> = Vec::new();
            let mut operand = "()".to_owned();
            let mut last = operand.clone();
            for (depth, (conversion, converted_ty)) in conversions.iter().enumerate() {
                let mut conversion_lines = Vec::new();
                let code = self.map_err_conversion(
                    conversion,
                    *converted_ty,
                    &operand,
                    &mut conversion_lines,
                )?;
                last = format!("baMeConv{suffix}x{depth}");
                arm_lines.extend(conversion_lines);
                arm_lines.push(format!("let {last} = {code}"));
                operand = last.clone();
            }
            pre.push(format!(
                "if {in_range} {{ {converted_value} }} else {{ {}; fail {wrapper} {{ value: {last} }} }}",
                arm_lines.join("; ")
            ));
            return Ok(crate::lower::block(&pre));
        }
        let captured = self.capture_result(base)?;
        let cap = self.unique_local(format!("baMeCap{suffix}"));
        let payload = self.unique_local(format!("baMeOk{suffix}"));
        let failed = self.unique_local(format!("baMeErr{suffix}"));
        let mut lines = vec![format!("let {cap} = {captured}")];
        // Every conversion runs exactly once, in chain order, inside the
        // failure arm: binding each result to its own local keeps effects
        // single and ordered even when a closure reads the payload twice.
        let mut arm_lines: Vec<String> = Vec::new();
        let mut operand = failed.clone();
        let mut last = operand.clone();
        let mut inline: Option<String> = None;
        for (depth, (conversion, converted_ty)) in conversions.iter().enumerate() {
            let mut conversion_lines = Vec::new();
            let code = self.map_err_conversion(
                conversion,
                *converted_ty,
                &operand,
                &mut conversion_lines,
            )?;
            if conversions.len() == 1 && conversion_lines.is_empty() {
                inline = Some(code);
                break;
            }
            last = format!("baMeConv{suffix}x{depth}");
            arm_lines.extend(conversion_lines);
            arm_lines.push(format!("let {last} = {code}"));
            operand = last.clone();
        }
        let failure = if let Some(code) = inline {
            format!("fail {wrapper} {{ value: {code} }}")
        } else {
            format!(
                "{{ {}; fail {wrapper} {{ value: {last} }} }}",
                arm_lines.join("; ")
            )
        };
        lines.push(format!(
            "match {cap} {{ .Ok({payload}) => {payload}, .Err({failed}) => {failure} }}"
        ));
        Ok(crate::lower::block(&lines))
    }

    pub(super) fn copy_sequence_element(&self, ty: Ty<'tcx>) -> Option<Ty<'tcx>> {
        if let Some(element) = self.scalar_sequence_element(ty) {
            return Some(element);
        }
        let element = self.sequence_element(ty)?;
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let generic = matches!(element.kind(), ty::Param(_) | ty::Alias(..));
        (self.tcx.type_is_copy_modulo_regions(env, element)
            && self.plain_copy_data(element)
            && !self.handwritten_clone(element)
            && (generic || (!element.has_non_region_param() && !self.program.types.borrowed(element))))
            .then_some(element)
    }

    // Only pass a whole exact chunk or its direct reborrow. Projecting
    // through the root of an indexed argument would discard its bounds.

    // Rust evaluates arguments left to right before the call. The rows
    // conversion setup runs ahead of the whole invocation, so a preceding
    // argument that reads or writes the converted memory would observe the
    // fictional extraction order. Materialize exactly those arguments into
    // temporaries emitted before the extraction — preserving Rust order —
    // and reject shapes that cannot be materialized exactly: non-Copy
    // values would change move semantics and marked values encode borrow
    // structure a temporary cannot reproduce. Arguments not mentioning the
    // affected memory are order-safe and stay inline.
    fn order_boundary_arguments(
        &mut self,
        args: &[&'tcx Expr<'tcx>],
        values: &mut [String],
        setup: &mut Vec<String>,
        index: usize,
    ) -> Result<(), String> {
        // Preceding arguments are materialized in positional order before
        // the extraction: Rust evaluates them before the call, and a
        // piecemeal selection would reorder a mentioning argument ahead of
        // earlier writes it must observe. Later arguments cannot be
        // materialized here — their values are not lowered yet — so they
        // must be inert and panic-free: no evaluation order observable
        // against the fictional extraction exists for them at all.
        let mut ordered = Vec::new();
        for position in 0..index {
            let value = values[position].clone();
            let (marker, inner) = if let Some(rest) = value.strip_prefix("move ") {
                ("move ", rest.to_string())
            } else if value.starts_with("mut ") {
                return Err("branch rows boundary argument ordering".into());
            } else {
                let arg_ty = self.check.expr_ty_adjusted(args[position]);
                let env = ty::TypingEnv::post_analysis(
                    self.tcx,
                    self.id.expect_local().to_def_id(),
                );
                if !self.tcx.type_is_copy_modulo_regions(env, arg_ty) {
                    return Err("branch rows boundary argument ordering".into());
                }
                ("", value.clone())
            };
            let serial = args[position].hir_id.local_id.as_u32();
            let tmp = self.unique_local(format!("baPreArg{serial}"));
            ordered.push((position, tmp.clone(), format!("let {tmp} = {inner}"), marker));
        }
        for (position, tmp, line, marker) in ordered {
            setup.push(line);
            values[position] = format!("{marker}{tmp}");
        }
        for position in (index + 1)..args.len() {
            if !self.inert_no_panic(args[position]) {
                return Err("branch rows boundary later argument".into());
            }
        }
        Ok(())
    }

    // An expression that can neither diverge nor effect any observable
    // mutation: literals, local paths, projections, constructors and
    // dereferences of the same. Calls, indexing and arithmetic are excluded
    // conservatively: each can panic or observe ordering.
    fn inert_no_panic(&self, expr: &Expr<'tcx>) -> bool {
        // Any custom overloaded deref in the projection chain can run user
        // code (panic, side effects through shared state): the expression is
        // inert only when every dereference is builtin.
        let overloaded = |e: &Expr<'tcx>| {
            self.check.type_dependent_def_id(e.hir_id).is_some()
                || self.check.expr_adjustments(e).iter().any(|adj| {
                    matches!(adj.kind, ty::adjustment::Adjust::Deref(ty::adjustment::DerefAdjustKind::Overloaded(_)))
                })
        };
        if overloaded(expr) {
            return false;
        }
        match expr.kind {
            E::Lit(_) | E::Path(_) => true,
            E::Field(base, _) | E::Unary(UnOp::Deref, base) => self.inert_no_panic(base),
            E::DropTemps(inner) | E::Use(inner, _) => self.inert_no_panic(inner),
            E::Tup(items) | E::Array(items) => {
                self.inert_construct(expr) && items.iter().all(|item| self.inert_no_panic(item))
            }
            E::Struct(_, fields, base) => {
                // The functional-update base is an arbitrary expression and
                // can panic or observe ordering; it must be inert as well.
                self.inert_construct(expr)
                    && fields.iter().all(|field| self.inert_no_panic(field.expr))
                    && match base {
                    hir::StructTailExpr::Base(rest) => self.inert_no_panic(rest),
                    hir::StructTailExpr::None => true,
                    _ => false,
                }
            }
            _ => false,
        }
    }

    // A boundary conversion is sound only when the callee cannot trap: the
    // blood ABI exposes traps with the place emptied, while in Rust no
    // extraction exists at all. The scan walks the callee bodies reachable
    // through local calls and rejects any construct that can diverge at
    // runtime: operators on non-primitive operands dispatch to user code,
    // divisions and indexing trap on their own, and trait dispatch on type
    // parameters resolves to arbitrary implementations.

    // Constructing a temporary of a type with drop glue runs user code when
    // the temporary dies (the glue can panic or touch shared state while the
    // place is emptied), so only drop-free constructions are inert.
    fn inert_construct(&self, expr: &Expr<'tcx>) -> bool {
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id.expect_local().to_def_id());
        !self
            .check
            .expr_ty(expr)
            .needs_drop(self.tcx, env)
    }


    fn exact_chunk_argument(&self, arg: &'tcx Expr<'tcx>) -> Option<String> {
        let ty::Ref(_, slice, _) = self.check.expr_ty_adjusted(arg).kind() else {
            return None;
        };
        if !slice.is_slice() {
            return None;
        }
        let local = match arg.kind {
            E::AddrOf(hir::BorrowKind::Ref, _, inner)
                if let E::Unary(UnOp::Deref, base) = inner.kind => base,
            _ => arg,
        };
        let chunk = self.mutable_slice_chunks.get(&self.expr_local(local)?)?;
        let start = chunk.start();
        Some(format!("{}[{start}..{start} + {}]", chunk.source, chunk.width))
    }

    // Bounds are in arrays, while the owner stores scalar lanes. Evaluate
    // the bounds and check the destination before evaluating the argument.
    fn write_chunk_range(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        argument: &'tcx Expr<'tcx>,
        fill: bool,
    ) -> Result<Option<String>, String> {
        let mut lines = Vec::new();
        let Some(view) = self.mutable_array_view(receiver, &mut lines)? else {
            return Ok(None);
        };
        let ty::Slice(row) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return Err("chunk range destination".into());
        };
        let ty::Array(element, width) = row.kind() else {
            return Err("chunk range element".into());
        };
        if width.try_to_target_usize(self.tcx) != Some(view.width)
            || !((element.is_numeric() && !wide_int(*element)) || element.is_bool() || element.is_char())
        {
            return Err("chunk range scalar".into());
        }
        let len = view.length(false);
        let value = self.unique_local("baChunkValue".into());
        let at = self.unique_local("baChunkIndex".into());
        let item = if fill {
            lines.push(format!("let {value}: {} = {}", self.ty(*row)?, self.expr(argument)?));
            value
        } else {
            if !matches!(self.check.expr_ty(argument).peel_refs().kind(),
                ty::Slice(item) | ty::Array(item, _) if item == row)
            {
                return Err("chunk range copy source".into());
            }
            lines.push(format!("let {value} = {}", self.expr(argument)?));
            lines.push(format!("assert {value}.len() == {len}"));
            format!("{value}[{at}]")
        };
        let chunk = MutableArrayChunk {
            source: view.source,
            width: view.width,
            at: at.clone(),
            offset: view.offset,
        };
        let writes = (0..view.width)
            .map(|i| format!("{} = {item}[{i}]", chunk.lane(i)))
            .collect::<Vec<_>>();
        lines.push(format!("for {at} in 0u64..{len} {}", block(&writes)));
        lines.push("()".into());
        Ok(Some(block(&lines)))
    }

    // Split siblings share one buffer. Naming the whole source slice would
    // keep a view alive across the destination writes in Blood.
    fn slice_copy_source(
        &mut self,
        source: &'tcx Expr<'tcx>,
        name: &str,
        index: &str,
        lines: &mut Vec<String>,
    ) -> Result<(String, String), String> {
        if matches!(source.kind, E::Path(_))
            && let Some(alias) = self.mutable_range_alias(source)
        {
            return Ok((alias.length(), format!("{}[{} + {index}]", alias.base, alias.start)));
        }
        lines.push(format!("let {name} = {}", self.expr(source)?));
        Ok((format!("{name}.len()"), format!("{name}[{index}]")))
    }

    // copy_from_slice never invokes Clone. A generic read must detach the
    // value through its Copy witness, including reads from an exact chunk.
    fn slice_copy_value(&self, source: Ty<'tcx>, access: String) -> Code {
        let element = self.copy_sequence_element(source).ok_or("copy_from_slice element")?;
        if matches!(element.kind(), ty::Param(_) | ty::Alias(..)) {
            let witness = self.copy_witness(element)?;
            return Ok(format!("{witness}.copy_value({access})"));
        }
        if element.is_primitive() && !wide_int(element) {
            return Ok(access);
        }
        Ok(format!("{access}.clone()"))
    }

    fn mutable_slice_chunk_copy_target(
        &self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Option<(crate::lower::MutableSliceChunk, Option<&'tcx Expr<'tcx>>)> {
        let mut target = receiver;
        while let E::Use(inner, _) | E::DropTemps(inner) | E::AddrOf(_, _, inner) = target.kind {
            target = inner;
        }
        if let E::Index(base, index, _) = target.kind {
            return self
                .mutable_slice_chunk(base)
                .map(|chunk| (chunk, Some(index)));
        }
        self.mutable_slice_chunk(target).map(|chunk| (chunk, None))
    }

    // `TrivialClone` is rustc's internal unsafe proof that cloning is a
    // bitwise copy. The standard library specializes slice filling on that
    // exact proof; consulting trait selection here preserves the same
    // distinction without relying on a crate or type name.
    fn trivial_clone(&self, value: Ty<'tcx>) -> bool {
        use rustc_infer::infer::TyCtxtInferExt;
        use rustc_infer::traits::Obligation;
        use rustc_middle::traits::ObligationCause;
        use rustc_trait_selection::traits::query::evaluate_obligation::InferCtxtExt;

        let tcx = self.tcx;
        let Some(trivial_clone) = tcx.lang_items().get(LangItem::TrivialClone) else {
            return false;
        };
        let infcx = tcx.infer_ctxt().build(ty::TypingMode::PostAnalysis);
        let obligation = Obligation::new(
            tcx,
            ObligationCause::dummy(),
            tcx.param_env(self.id),
            ty::TraitRef::new(tcx, trivial_clone, [ty::GenericArg::from(value)]),
        );
        infcx.predicate_must_hold_modulo_regions(&obligation)
    }

    // The tail expression of the enclosing body block, with compiler
    // wrappers peeled: only there a Result value is the return value.
    pub(super) fn is_body_tail(&self, e: &'tcx Expr<'tcx>) -> bool {
        if self.in_closure {
            return false;
        }
        let Some(local) = self.id.as_local() else {
            return false;
        };
        let body = self.tcx.hir_body_owned_by(local);
        let E::Block(block, _) = body.value.kind else {
            return false;
        };
        let Some(mut tail) = block.expr else {
            return false;
        };
        loop {
            match tail.kind {
                E::DropTemps(inner) | E::Use(inner, _) => tail = inner,
                _ => break,
            }
        }
        tail.hir_id == e.hir_id
    }

    // Follow only proven whole-receiver reborrows. Every step descends
    // into the receiver expression, ending at the original place.
    fn chain_root(&self, mut owner: &'tcx Expr<'tcx>) -> &'tcx Expr<'tcx> {
        while let E::MethodCall(..) = owner.kind
            && let Some((loan, parent)) = self.loan_source(owner)
            && loan.input == 0
            && matches!(loan.kind, crate::program::LoanProjectionKind::Whole(_))
        {
            owner = parent;
        }
        owner
    }

    fn reference_field_call(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Code {
        let target = self.check.type_dependent_def_id(expr.hir_id).ok_or("reference field")?;
        let site = self.check.node_args(expr.hir_id);
        let key = Key {
            id: target,
            args: Some(self.tcx.erase_and_anonymize_regions(site)),
            array_views: 0,
        };
        self.invoke_instantiated(key, &[receiver], None, Some(site), None, Some((expr.hir_id, expr.span)))
    }

    pub(super) fn mutable_loan_receiver(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<(String, String, String, Option<String>)>, String> {
        if !matches!(
            self.check.expr_ty(receiver).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) {
            return Ok(None);
        }
        if let E::MethodCall(_, base, [], _) = receiver.kind
            && self.program.functions[&self.key].reference_receivers.contains(&base.hir_id)
        {
            let name = self.unique_local(format!("baField{}", receiver.hir_id.local_id.as_u32()));
            let value = self.reference_field_call(receiver, base)?;
            return Ok(Some((name, value, String::new(), None)));
        }
        let mut extraction = receiver;
        let mut unwrapped = false;
        loop {
            while let E::DropTemps(inner) | E::Use(inner, _) = extraction.kind {
                extraction = inner;
            }
            let E::MethodCall(_, inner, [], _) = extraction.kind else {
                break;
            };
            let Some(id) = self.check.type_dependent_def_id(extraction.hir_id) else {
                break;
            };
            let name = self.tcx.item_name(id);
            if !matches!(name.as_str(), "unwrap" | "expect") {
                break;
            }
            let ty::Adt(def, _) = self.check.expr_ty(inner).kind() else {
                break;
            };
            if !self.tcx.is_lang_item(def.did(), LangItem::Option) {
                break;
            }
            extraction = inner;
            unwrapped = true;
        }
        let Some((loan, owner)) = self.loan_source(extraction) else {
            return Ok(None);
        };
        let owner = self.chain_root(owner);
        if let Some(root) = self.place_root(owner) {
            for arg in args {
                let mut scan = KeyUseScan {
                    check: &self.check,
                    key: root,
                    found: false,
                };
                intravisit::walk_expr(&mut scan, arg);
                if scan.found {
                    return Err("mutable loan owner overlap".into());
                }
            }
        }
        // An inner reborrow consumes its own claim. Preserve the outer
        // claim for the next call without granting one to later siblings.
        let outer_claim = std::mem::replace(&mut self.loan_claimed, true);
        let extraction_code = if unwrapped {
            let option = self.expr(extraction)?;
            let binding =
                self.unique_local(format!("baLoanSome{}", receiver.hir_id.local_id.as_u32()));
            format!(
                "match {option} {{ .Some({binding}) => {binding}, .None => {{ assert false }} }}"
            )
        } else {
            self.expr(receiver)?
        };
        self.loan_claimed = outer_claim;
        let mut setup = Vec::new();
        let Some(owner_place) = self.exclusive_place(owner, &mut setup)? else {
            return Err("mutable loan owner place".into());
        };
        if !setup.is_empty() {
            return Err("computed mutable loan owner".into());
        }
        let loan_name = self.unique_local(format!("baLoan{}", receiver.hir_id.local_id.as_u32()));
        let direct_place = match loan.kind {
            crate::program::LoanProjectionKind::Whole(_) => Some(owner_place.clone()),
            crate::program::LoanProjectionKind::MapValue(_) => Some(loan.kind.slot(&loan_name)),
            _ => None,
        };
        let writeback = if direct_place.is_some() {
            String::new()
        } else {
            self.loan_writeback_place(&owner_place, &loan, &loan_name, extraction, &mut setup)?
        };
        // Only a match arm currently has a slot for the captured position.
        if !setup.is_empty() {
            return Err("indexed loan requires direct match".into());
        }
        Ok(Some((loan_name, extraction_code, writeback, direct_place)))
    }

    // Extending a Vec with a borrowed associated slice copies its elements
    // immediately. Expose that snapshot as an owned operation: Blood views
    // cannot escape the temporary receiver through a generic destination.
    fn extend_projected_slice(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        source: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
    ) -> Code {
        let mut lines = Vec::new();
        let place = self.exclusive_place(receiver, &mut lines)?.ok_or("owned slice destination")?;
        let copy = self.projected_slice_snapshot(source, element, &mut lines)?;
        let index = self.unique_local("baSnapshotIndex".into());
        lines.push(format!("for {index} in 0..{copy}.len() {{ {place}.push(move {copy}[{index}].clone()) }}"));
        lines.push("()".into());
        Ok(block(&lines))
    }

    // Vec::from_elem clones n - 1 times and moves the original into
    // the last slot. Even a Copy type can customize Clone.
    pub(super) fn repeat_with_clone(
        &mut self,
        element: Ty<'tcx>,
        value: String,
        count: String,
        [item, length, output]: [String; 3],
    ) -> Code {
        let ty = self.ty(element)?;
        if self.program.types.handwritten_clone_data(element)
            && !self.handwritten_clone(element)
        {
            return Err("vector repetition needs an external Clone implementation".into());
        }
        let cloned = self.structural_witness_clone(item.clone(), element, 0)?;
        Ok(block(&[
            format!("let {item}: {ty} = {value}"),
            format!("let {length}: u64 = {count}"),
            format!("let {output}: Vec<{ty}> = []"),
            format!("while {output}.len() + 1u64 < {length} {{ {output}.push({cloned}) }}"),
            format!("if {length} != 0u64 {{ {output}.push(move {item}) }}"),
            output,
        ]))
    }

    pub(super) fn projected_slice_snapshot(
        &mut self,
        source: &'tcx Expr<'tcx>,
        element: Ty<'tcx>,
        lines: &mut Vec<String>,
    ) -> Code {
        let tcx = self.tcx;
        let E::MethodCall(_, value, [], _) = source.kind else {
            return Err("associated slice method".into());
        };
        let owner = match *self.check.expr_ty(value).kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => inner,
            _ => self.check.expr_ty(value),
        };
        let ty::Param(param) = *owner.kind() else {
            return Err("associated slice owner".into());
        };
        let method = self.check.type_dependent_def_id(source.hir_id).ok_or("slice method")?;
        let tr = tcx.trait_of_assoc(method).ok_or("slice trait")?;
        let signature = tcx.fn_sig(method).instantiate_identity().skip_binder();
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        if self.key.args.is_some() || tr.is_local() || signature.safety().is_unsafe()
            || track_caller(tcx, method)
            || !self.trait_bound_proven(tr, owner)
            || self.check.node_args(source.hir_id).len() != 1
            || self.check.node_args(source.hir_id).type_at(0) != owner
            || !matches!(signature.inputs(), [input] if matches!(input.kind(),
                ty::Ref(_, t, hir::Mutability::Not) if t.is_param(0)))
            || !matches!(self.check.expr_ty(source).kind(), ty::Ref(_, t, hir::Mutability::Not)
                if matches!(t.kind(), ty::Slice(elem) if *elem == element))
            || !matches!(element.kind(), ty::Alias(_, alias)
                if matches!(alias.kind, ty::AliasTyKind::Projection { def_id }
                    if tcx.parent(def_id) == tr && alias.args.type_at(0) == owner))
            || !tcx.type_is_copy_modulo_regions(env, owner)
            || !tcx.type_is_copy_modulo_regions(env, element)
        {
            return Err("unproven associated slice copy".into());
        }
        let rendered = self.ty(element)?;
        let value = self.expr(value)?;
        let snapshot = if self.component_ops.is_some() {
            self.component_arg(method, owner, ComponentKind::Snapshot)?
        } else {
            let name = format!("BaOwned_{}_{}", crate::types::trait_name(tcx, tr), ident(tcx.item_name(method)));
            // A component variant replaces the snapshot with a callback.
            // Ordinary generic calls must forward it on the actual owner.
            if self.program.functions[&self.key].component_ops.is_empty() {
                let args = tcx.mk_args(&[owner.into(), element.into()]);
                self.method_witnesses.push((rustc_span::Symbol::intern(&name), args));
            } else {
                let parameter = crate::types::type_param_name(param.name, param.index);
                self.owned_slice_bounds.insert((parameter, format!("{name}<{rendered}>")));
            }
            self.program.types.witness_declarations.borrow_mut().insert(
                name.clone(), format!("pub trait {name}<T> {{ fn snapshot(arg0: Self) -> Vec<T> }}")
            );
            format!("{name}.snapshot")
        };
        let copy = self.unique_local("baSnapshot".into());
        lines.push(format!("let {copy}: Vec<{rendered}> = {snapshot}({value})"));
        Ok(copy)
    }

    // A dependency can expose a formatter over two borrowed inputs and
    // a caller-owned output buffer. Its provider must run the resolved
    // method on that buffer, including any writes before a panic.
    fn external_buffer_writer(
        &mut self,
        method: DefId,
        args: &[&'tcx Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let [receiver, left, right, dst] = args else { return Ok(None) };
        let tcx = self.tcx;
        if !tcx.visibility(method).is_public()
            || tcx.trait_of_assoc(method).is_some()
            || tcx.generics_of(method).count() != 0
            || track_caller(tcx, method)
            || !args.iter().all(|arg| crate::program::builtin_reborrow(self.check.expr_adjustments(arg)))
            || !self.local_field_place(receiver)
            || !matches!(left.kind, E::Field(base, _) if self.local_field_place(base)
                && crate::program::builtin_reborrow(self.check.expr_adjustments(base)))
            || !self.fixed_local(right)
            || !self.fixed_local(dst)
            || self.origin(dst).is_none()
        {
            return Ok(None);
        }
        let sig = tcx.fn_sig(method).instantiate_identity().skip_normalization().skip_binder();
        let [owner, first, second, output] = sig.inputs() else { return Ok(None) };
        let ty::Ref(_, record, hir::Mutability::Not) = *owner.kind() else { return Ok(None) };
        let ty::Adt(def, _) = *record.kind() else { return Ok(None) };
        let ty::Ref(_, input, hir::Mutability::Not) = *first.kind() else { return Ok(None) };
        let ty::Ref(_, buffer, hir::Mutability::Mut) = *output.kind() else { return Ok(None) };
        let types = &self.program.types;
        if sig.safety().is_unsafe()
            || !sig.output().is_unit()
            || !sig.inputs().iter().all(|arg| {
                matches!(arg.kind(), ty::Ref(region, ..) if matches!(region.kind(), ty::ReBound(..)))
            })
            || def.did().krate != method.krate
            || !def.is_struct()
            || !record.is_freeze(tcx, ty::TypingEnv::fully_monomorphized())
            || types.is_partial_view(record)
            || !matches!(second.kind(), ty::Ref(_, other, hir::Mutability::Not) if *other == input)
        {
            return Ok(None);
        }
        let ty::Adt(container, params) = *buffer.kind() else { return Ok(None) };
        let bytes = matches!(input.kind(), ty::Slice(byte) if *byte == tcx.types.u8)
            && tcx.is_diagnostic_item(sym::Vec, container.did())
            && types.global_allocator(params)
            && params.type_at(0) == tcx.types.u8;
        let text = input.is_str() && tcx.is_lang_item(container.did(), LangItem::String);
        if !bytes && !text {
            return Ok(None);
        }
        let service = format!("BaWrite_{}_{}", types.external_name(def.did()), tcx.item_name(method));
        let carrier = self.ty(record)?;
        let data = self.ty(*first)?;
        let dest = self.ty(buffer)?;
        let owner = self.expr(receiver)?;
        let first = self.expr(left)?;
        let second = self.expr(right)?;
        let out = self.expr(dst)?;
        self.require_format_service(
            &service,
            format!("fn write(receiver: {carrier}, first: {data}, second: {data}, mut dst: {dest});"),
        )?;
        Ok(Some(format!("{service}.write({owner}, {first}, {second}, mut {out})")))
    }

    pub(super) fn method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if let Some(call) = self.direct_hook_call(e) {
            return call;
        }
        if let Some(read) = &self.program.functions[&self.key].indexed_read
            && let Some(op) = read.text.get(&e.hir_id)
        {
            return self.indexed_text(op);
        }
        if let Some(slots) = &self.program.functions[&self.key].rc_slots
            && let Some(op) = slots.operations.get(&e.hir_id)
        {
            return self.rc_slot(op);
        }
        if !self.chunk_origins.is_empty()
            && let [base] = args
            && let Some(offset) = self.chunk_offset(e, receiver, base)
        {
            return offset;
        }
        if let [value] = args
            && let Some(finite) = self.decimal_format_kind(e, receiver)
            && (self.decimal_new(receiver)
                || self.expr_local(receiver).is_some_and(|key| self.decimal_buffers.contains(&key)))
        {
            return self.decimal_text(value, finite);
        }
        let function = &self.program.functions[&self.key];
        if let Some((base, field)) = self.shared_getter(e) {
            return Ok(format!("{}.{field}", self.expr(base)?));
        }
        if function.reference_receivers.contains(&receiver.hir_id) {
            if self.check.expr_ty(e).is_mutable_ptr() {
                return Err("unclaimed mutable reference field".into());
            }
            let value = self.reference_field_call(e, receiver)?;
            return Ok(format!("{value}[0]"));
        }
        if function.field_slice.as_ref().is_some_and(|view| view.expects(e.hir_id)) {
            let value = self.unique_local(format!("baValidated{}", e.hir_id.local_id.as_u32()));
            let result = self.expr(receiver)?;
            return Ok(format!("(match {result} {{ .Ok({value}) => {value}, .Err(_) => {{ assert false }} }})"));
        }
        if function.field_slice.as_ref().is_some_and(|view| view.lender(e.hir_id)) {
            let target = self.check.type_dependent_def_id(e.hir_id).ok_or("slice lender")?;
            let site = self.check.node_args(e.hir_id);
            let key = self.call_key(target, site)?;
            return self.invoke_instantiated(
                key, &[receiver], None, Some(site), None, Some((e.hir_id, e.span)),
            );
        }
        if function.field_slice.as_ref().is_some_and(|view| view.forwards(e.hir_id)) {
            let target = self.check.type_dependent_def_id(e.hir_id).ok_or("slice holder call")?;
            let key = Key::original(target);
            if !self.program.functions.get(&key)
                .and_then(|f| f.field_slice.as_ref()).is_some_and(|v| v.consumed())
            {
                return Err("unproven slice holder".into());
            }
            let local = self.unique_local(format!("baHolder{}", e.hir_id.local_id.as_u32()));
            let init = self.expr(receiver)?;
            let site = self.check.node_args(e.hir_id);
            let call = self.invoke_instantiated(
                key, &[receiver], None, Some(site), Some(&[&local]), Some((e.hir_id, e.span)),
            )?;
            return Ok(block(&[format!("let {local} = {init}"), call]));
        }
        if let Some(view) = &function.field_slice && view.borrow == e.hir_id {
            // The proven conversion may include the standard Vec to slice
            // deref. Project the field directly, before trait dispatch.
            if let Some(path) = &view.getter {
                return Ok(format!("{}.{}[..]", function.params[0].0, path.join(".")));
            }
            return Ok(format!("{}[..]", self.expr(receiver)?));
        }
        if let Some(read) = self.program.types.optional_rc_member(self.check.raw, e) {
            let slot = format!("{}.{}", self.expr(read.base)?, read.name);
            return Ok(if read.predicate {
                format!("(match {slot} {{ .Some(flag) => flag, .None => false }})")
            } else {
                slot
            });
        }
        if let Some(&index) = function.virtual_calls.get(&e.hir_id) {
            if let Some(transform) = function.getter_transforms.get(&e.hir_id) {
                return self.getter_transform(transform, function.params[index].0.clone());
            }
            return self.bound_callback(index, args);
        }
        if args.is_empty()
            && let Some(count) = self.byte_search_count(e, receiver)?
        {
            return Ok(count);
        }
        if args.is_empty()
            && self
                .check
                .type_dependent_def_id(e.hir_id)
                .filter(|method| self.tcx.item_name(*method).as_str() == "try_into")
                .and_then(|method| implemented_trait(self.tcx, method))
                .is_some_and(|tr| self.tcx.is_diagnostic_item(sym::TryInto, tr))
            && let Some(converted) = self.array_copy_result(e, receiver)?
        {
            return Ok(converted);
        }
        if let Some(modify_id) = self.check.type_dependent_def_id(e.hir_id)
            && self.tcx.item_name(modify_id).as_str() == "and_modify"
            && let [callback] = args
            && let Some((map_receiver, key)) = (match self.tree_entry_place(receiver)? {
                some @ Some(_) => some,
                None => self.hash_entry_place(receiver)?,
            })
        {
            // A statement-scoped BTreeMap entry does not expose its Entry
            // object. If the key is occupied, and_modify invokes the closure
            // with exclusive access to that one value. Copying the inert
            // value out and deferring the single writeback is therefore
            // unobservable even when the closure exits through a failure:
            // Rust does not allow independent access to the map while the
            // entry borrow is live.
            if !matches!(
                self.tcx.parent_hir_node(e.hir_id),
                hir::Node::Stmt(stmt) if matches!(stmt.kind, StmtKind::Semi(_))
            ) {
                return Err("entry modifier result".into());
            }
            if !matches!(self.tcx.crate_name(modify_id.krate).as_str(), "alloc" | "std")
                || self.tcx.trait_of_assoc(modify_id).is_some()
            {
                return Err("entry modifier".into());
            }
            let map_ty = self.check.expr_ty(map_receiver).peel_refs();
            let ty::Adt(_, params) = map_ty.kind() else {
                return Err("entry modifier receiver".into());
            };
            let key_ty = params.type_at(0);
            let value_ty = params.type_at(1);
            let hash_entry = self.program.types.concrete_hash_map(map_ty);
            if wide_int(key_ty)
                || !self.program.types.is_copy(key_ty)
                || !self.program.types.snapshot_cloneable_data(value_ty)
                || !hash_entry && !self.blood_ordered(key_ty)
            {
                return Err("entry modifier requires ordered snapshot data".into());
            }
            let callback_expr = match callback.kind {
                E::Path(ref path)
                    if let Res::Local(binding) = self.check.qpath_res(path, callback.hir_id)
                        && let Some(&local) = self.local_closures.get(&binding) =>
                {
                    local
                }
                _ => callback,
            };
            let E::Closure(closure) = callback_expr.kind else {
                return Err("entry modifier capture".into());
            };
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            for capture in self.tcx.closure_captures(closure.def_id) {
                let capture_ty = self.check.instantiate(capture.place.ty());
                match capture.info.capture_kind {
                    ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
                        if self.program.types.cloneable_data(capture_ty) => {}
                    ty::UpvarCapture::ByValue
                        if self.tcx.type_is_copy_modulo_regions(env, capture_ty) => {}
                    _ => return Err("entry modifier capture".into()),
                }
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(map_receiver, &mut lines)? else {
                return Err("entry modifier receiver".into());
            };
            let key_blood = self.ty(key_ty)?;
            let value_blood = self.ty(value_ty)?;
            let suffix = e.hir_id.local_id.as_u32();
            let ok = self.unique_local(format!("baModifyKey{suffix}"));
            let cur = self.unique_local(format!("baModifyValue{suffix}"));
            lines.push(format!("let {ok}: {key_blood} = {}", self.expr(key)?));
            if self.program.types.concrete_hash_map(map_ty) {
                // Hash entry: the same copy-out/writeback argument as the
                // ordered map — the entry borrow is exclusive, so no observer
                // can distinguish the deferred reinsertion. Copy keys only:
                // the key is needed for both the lookup and the reinsertion.
                if matches!(key_ty.kind(), ty::Param(_)) {
                    self.require_hash_bounds(key_ty)?;
                } else if !self.program.types.hash_key(key_ty) {
                    return Err("entry modifier key".into());
                }
                let probe = self.unique_local(format!("baModifyProbe{suffix}"));
                let wrapped = self.unique_local(format!("baModifyWrapped{suffix}"));
                let mut effect = vec![
                    format!("let {cur}: {value_blood} = {wrapped}.clone()"),
                    format!("defer {place}.insert({ok}, move {cur})"),
                ];
                let body = self.closure(callback, &[&cur], &mut effect)?;
                effect.push(body);
                lines.push(format!("let {probe} = ({place}.lookup({ok}))"));
                lines.push(format!(
                    "if {probe} is .Some({wrapped}) {}",
                    block(&effect)
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let at = self.unique_local(format!("baModifyAt{suffix}"));
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {place}.len() && {place}[{at}].0 < {ok} {{ {at} = {at} + 1 }}"
            ));
            let mut effect = vec![format!("let {cur}: {value_blood} = ({place}[{at}].1).clone()")];
            effect.push(format!("defer {place}[{at}] = ({ok}, {cur})"));
            let body = self.closure(callback, &[&cur], &mut effect)?;
            effect.push(body);
            lines.push(format!(
                "if {at} < {place}.len() && {place}[{at}].0 == {ok} {}",
                block(&effect)
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if let Some(or_id) = self.check.type_dependent_def_id(e.hir_id)
            && self.tcx.item_name(or_id).as_str() == "or_insert"
            && let [default] = args
            && let Some(chain) = (match self.hash_entry_place(receiver)? {
                Some((map, key)) => Some((map, key, None)),
                None => self
                    .hash_entry_modify_chain(receiver)?
                    .map(|(map, key, callback)| (map, key, Some(callback))),
            })
        {
            let (map_receiver, key, chain_callback) = chain;
            // `map.entry(key).or_insert(default)` as a statement: insert the
            // default only when the key is vacant. The Entry object never
            // escapes the chain. The default evaluates before the insertion
            // in Rust as well — arguments first, then the method — and the
            // lookup happens inside the method, so the correct order is:
            // key, then default, then the vacancy check.
            if !matches!(
                self.tcx.parent_hir_node(e.hir_id),
                hir::Node::Stmt(stmt) if matches!(stmt.kind, StmtKind::Semi(_))
            ) {
                return Err("or_insert result".into());
            }
            if !matches!(self.tcx.crate_name(or_id.krate).as_str(), "alloc" | "std")
                || self.tcx.trait_of_assoc(or_id).is_some()
            {
                return Err("or_insert identity".into());
            }
            let map_ty = self.check.expr_ty(map_receiver).peel_refs();
            let ty::Adt(_, params) = map_ty.kind() else {
                return Err("or_insert receiver".into());
            };
            let key_ty = params.type_at(0);
            let value_ty = params.type_at(1);
            if !self.program.types.is_copy(key_ty)
                || !self.program.types.cloneable_data(value_ty)
            {
                return Err("or_insert copy".into());
            }
            if matches!(key_ty.kind(), ty::Param(_)) {
                self.require_hash_bounds(key_ty)?;
            } else if !self.program.types.hash_key(key_ty) {
                return Err("or_insert key".into());
            }
            if let Some(callback) = chain_callback {
                // Chained and_modify(..).or_insert(..): the closure runs on
                // the occupied value first; the default evaluates after the
                // closure (argument evaluation order of the outer call) but
                // before the vacancy decision. The closure shape is
                // restricted exactly as in the standalone and_modify
                // lowering, plus the write-ordering scan: every write to
                // the entry value must sit in the closure's final statement,
                // so no trap can expose a partially mutated value — the
                // copy-out/writeback is then unobservable.
                let callback_expr = match callback.kind {
                    E::Path(ref path)
                        if let Res::Local(binding) = self.check.qpath_res(path, callback.hir_id)
                            && let Some(&local) = self.local_closures.get(&binding) =>
                    {
                        local
                    }
                    _ => callback,
                };
                let E::Closure(closure) = callback_expr.kind else {
                    return Err("or_insert chain capture".into());
                };
                let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                for capture in self.tcx.closure_captures(closure.def_id) {
                    let capture_ty = self.check.instantiate(capture.place.ty());
                    match capture.info.capture_kind {
                        ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
                            if self.program.types.cloneable_data(capture_ty) => {}
                        ty::UpvarCapture::ByValue
                            if self.tcx.type_is_copy_modulo_regions(env, capture_ty) => {}
                        _ => return Err("or_insert chain capture".into()),
                    }
                }
                if !self.entry_writes_final_only(closure) {
                    return Err("or_insert chain mutation ordering".into());
                }
                if !self.program.types.snapshot_cloneable_data(value_ty) {
                    return Err("or_insert chain value".into());
                }
                let mut lines = Vec::new();
                let Some(place) = self.exclusive_place(map_receiver, &mut lines)? else {
                    return Err("or_insert receiver".into());
                };
                let key_blood = self.ty(key_ty)?;
                let value_blood = self.ty(value_ty)?;
                let suffix = e.hir_id.local_id.as_u32();
                let ok = self.unique_local(format!("baOrKey{suffix}"));
                let dv = self.unique_local(format!("baOrValue{suffix}"));
                let probe = self.unique_local(format!("baOrProbe{suffix}"));
                let cur = self.unique_local(format!("baOrCurrent{suffix}"));
                let wrapped = self.unique_local(format!("baOrWrapped{suffix}"));
                lines.push(format!("let {ok}: {key_blood} = {}", self.expr(key)?));
                lines.push(format!("let {probe} = ({place}.lookup({ok}))"));
                let mut effect = vec![
                    format!("let {cur}: {value_blood} = {wrapped}.clone()"),
                    format!("defer {place}.insert({ok}, move {cur})"),
                ];
                let closure_body = self.closure(callback, &[&cur], &mut effect)?;
                effect.push(closure_body);
                lines.push(format!(
                    "if {probe} is .Some({wrapped}) {}",
                    block(&effect)
                ));
                lines.push(format!("let {dv}: {value_blood} = {}", self.expr(default)?));
                lines.push(format!(
                    "if {probe} is .None {{ {place}.insert({ok}, move {dv}) }}"
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(map_receiver, &mut lines)? else {
                return Err("or_insert receiver".into());
            };
            let key_blood = self.ty(key_ty)?;
            let value_blood = self.ty(value_ty)?;
            let suffix = e.hir_id.local_id.as_u32();
            let ok = self.unique_local(format!("baOrKey{suffix}"));
            let dv = self.unique_local(format!("baOrValue{suffix}"));
            let probe = self.unique_local(format!("baOrProbe{suffix}"));
            lines.push(format!("let {ok}: {key_blood} = {}", self.expr(key)?));
            lines.push(format!("let {dv}: {value_blood} = {}", self.expr(default)?));
            lines.push(format!("let {probe} = ({place}.lookup({ok}))"));
            lines.push(format!(
                "if {probe} is .None {{ {place}.insert({ok}, move {dv}) }}"
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if self
            .check
            .type_dependent_def_id(e.hir_id)
            .is_some_and(|mid| self.tcx.item_name(mid).as_str() == "push")
            && let [item] = args
            && let Some((map_receiver, key)) = self.entry_vec_push_place(receiver)?
        {
            // `map.entry(key).or_insert_with(Vec::new).push(item)` and the
            // `or_default()` form on a Vec value: blood never hands out a
            // mutable reference into a map, but the entry temporary is
            // statement-scoped and exclusive, so copying the vector out,
            // pushing and reinserting is indistinguishable. Both default
            // forms build an empty vector lazily, which the lookup fallback
            // reproduces exactly.
            let elem_ty = match self.check.expr_ty(receiver).peel_refs().kind() {
                ty::Adt(def, vargs) if self.tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    vargs.type_at(0)
                }
                _ => return Err("entry push element".into()),
            };
            let key_ty = self.check.expr_ty(key).peel_refs();
            if !self.program.types.is_copy(elem_ty) || !self.program.types.is_copy(key_ty) {
                return Err("entry push copy".into());
            }
            let mut lines = Vec::new();
            let Some(map) = self.exclusive_place(map_receiver, &mut lines)? else {
                return Err("entry push receiver".into());
            };
            let n = e.hir_id.local_id.as_u32();
            let k = self.unique_local(format!("baEntryKey{n}"));
            let v = self.unique_local(format!("baEntryValue{n}"));
            let cur = self.unique_local(format!("baEntryCurrent{n}"));
            let kt = self.ty(key_ty)?;
            let et = self.ty(elem_ty)?;
            lines.push(format!("let {k}: {kt} = {}", self.expr(key)?));
            // Rust inserts the empty vector the moment or_default/or_insert_with
            // runs, before the pushed value is evaluated. When the value
            // expression exits early (`?`, break, return) the empty vector
            // stays in the map, so the insertion must happen first here too.
            lines.push(format!("let {cur}: Vec<{et}> = ({map}.lookup({k})).unwrap_or([])"));
            lines.push(format!("{map}.insert({k}, {cur})"));
            lines.push(format!("let {v}: {et} = {}", self.expr(item)?));
            let after = self.unique_local(format!("baEntryAfter{n}"));
            lines.push(format!(
                "let {after}: Vec<{et}> = ({map}.lookup({k})).unwrap_or([])"
            ));
            lines.push(format!("{after}.push({v})"));
            lines.push(format!("{map}.insert({k}, {after})"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if matches!(
            self.check.expr_ty(receiver).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) {
            let owner = self.chain_root(receiver);
            let owner_ty = self.check.expr_ty(owner);
            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
            if owner.hir_id != receiver.hir_id
                && !owner.is_syntactic_place_expr()
                && !owner_ty.is_ref()
                && !self.loan_receivers.contains_key(&owner.hir_id)
                && !owner_ty.has_escaping_bound_vars()
                && !owner_ty.needs_drop(self.tcx, env)
                && owner_ty.is_freeze(self.tcx, env)
            {
                let temporary =
                    self.unique_local(format!("baLoanTemp{}", owner.hir_id.local_id.as_u32()));
                let rendered = self.ty(owner_ty)?;
                let value = self.expr(owner)?;
                self.loan_receivers.insert(owner.hir_id, temporary.clone());
                self.temporary_loan_roots
                    .insert(owner.hir_id, temporary.clone());
                let result = self.loan_method(e, receiver, args, true);
                self.temporary_loan_roots.remove(&owner.hir_id);
                self.loan_receivers.remove(&owner.hir_id);
                return Ok(block(&[
                    format!("let {temporary}: {rendered} = {value}"),
                    result?,
                ]));
            }
        }
        self.loan_method(e, receiver, args, false)
    }

    fn loan_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
        temporary: bool,
    ) -> Code {
        if let Some((loan_name, extraction, writeback, direct_place)) =
            self.mutable_loan_receiver(receiver, args)?
        {
            let output = self.check.expr_ty(e);
            let region_escape = output.walk().any(|arg| {
                arg.as_region()
                    .is_some_and(|region| region != self.tcx.lifetimes.re_static)
            });
            let reborrow = self.loan_claimed
                && direct_place.is_some()
                && matches!(output.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                && self.chain_root(e).hir_id != e.hir_id;
            // A by-value metadata snapshot can contain shared input text.
            // Do not let a reference to the temporary itself escape.
            let snapshot = temporary
                && !output.is_ref()
                && self.program.types.snapshot_cloneable_data(output)
                && output.is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id));
            // A setter chain used as a statement drops its final reference
            // immediately. A returned guard may have observable Drop effects.
            let discarded_reference = output.is_ref()
                && matches!(self.tcx.parent_hir_node(e.hir_id),
                    hir::Node::Stmt(stmt) if matches!(stmt.kind, StmtKind::Semi(_)));
            if (self.program.types.borrowed(output) || region_escape)
                && !reborrow
                && !snapshot
                && !discarded_reference
            {
                return Err("mutable loan escape".into());
            }
            let loan_place = direct_place.unwrap_or_else(|| format!("{loan_name}[0]"));
            self.loan_receivers.insert(receiver.hir_id, loan_place);
            let result = self.method_inner(e, receiver, args);
            self.loan_receivers.remove(&receiver.hir_id);
            let result = result?;
            let mut lines = vec![format!("let {loan_name} = {extraction}")];
            if !writeback.is_empty() {
                lines.push(format!("defer {writeback}"));
            }
            lines.push(result);
            return Ok(block(&lines));
        }
        self.method_inner(e, receiver, args)
    }

    // A method whose receiver is a bounded type parameter reached through an
    // auto-deref (`C: Deref<Target = [T]>`) reads the target through the Deref
    // witness. Reads are exact: while the shared borrow is live Rust forbids
    // mutating the owner, so the witness view observes the same data. Mutation
    // through the witness is rejected by Blood and stays a TODO.
    // The impl of `owner` for a concrete dependency type, when exactly one
    // impl in the dependency graph has that self type.
    fn resolve_cross_impl(
        &mut self,
        owner: rustc_span::def_id::DefId,
        actual: rustc_middle::ty::Ty<'tcx>,
    ) -> Option<rustc_span::def_id::DefId> {
        let erased = self.tcx.erase_and_anonymize_regions(actual);
        // This lookup has only Self, unlike external_coherent_impl_method
        // which checks the whole trait reference. A blanket impl such as
        // Into<U> for T cannot determine U from the receiver alone.
        let candidates: Vec<_> = self
            .tcx
            .all_impls(owner)
            .filter(|&imp| {
                if imp.is_local() || self.tcx.impl_polarity(imp) != ty::ImplPolarity::Positive {
                    return false;
                }
                let self_ty = self.tcx.erase_and_anonymize_regions(
                    self.tcx
                        .type_of(imp)
                        .instantiate_identity()
                        .skip_normalization(),
                );
                if !self_ty.has_non_region_param() {
                    return self_ty == erased;
                }
                let mut map = HashMap::new();
                matches!(self_ty.kind(), ty::Adt(..))
                    && Self::match_impl_type(self_ty, erased, &mut map)
                    && self.tcx.generics_of(imp).own_params.iter().all(|param| {
                        matches!(param.kind, ty::GenericParamDefKind::Lifetime)
                            || map.contains_key(&param.index)
                    })
            })
            .collect();
        match candidates[..] {
            [only] => Some(only),
            _ => None,
        }
    }

    fn register_std_range_iterator_impl(
        &mut self,
        owner: rustc_span::def_id::DefId,
        actual: rustc_middle::ty::Ty<'tcx>,
        required_operations: &[crate::lower::Operation<'tcx>],
    ) -> Result<bool, String> {
        if self.tcx.lang_items().iterator_trait() != Some(owner)
            || !self.program.types.integer_range(actual)
        {
            return Ok(false);
        }
        let ty::Adt(_, args) = actual.kind() else {
            return Ok(false);
        };
        let Ok(item) = self.program.types.blood(args.type_at(0)) else {
            return Ok(false);
        };
        let Ok(implementor) = self.program.types.blood(actual) else {
            return Ok(false);
        };
        let reductions_safe = self.resolve_cross_impl(owner, actual).is_some_and(|imp| {
            let implemented = self.tcx.impl_item_implementor_ids(imp);
            let next = self.tcx.lang_items().get(LangItem::IteratorNext);
            let overridden = self.tcx.associated_items(owner).in_definition_order().any(|method| {
                matches!(method.name().as_str(), "try_fold" | "fold" | "sum")
                    && implemented.contains_key(&method.def_id)
            });
            next.is_some_and(|next| implemented.contains_key(&next)) && !overridden
        });
        if required_operations.iter().filter(|op| op.owner == owner)
            .any(|op| !self.program.range_iterator_operation_supported(op, &item, reductions_safe))
        {
            return Err("range Iterator operation witness".into());
        }
        let entry = (owner, implementor, item, reductions_safe);
        let mut impls = self.program.std_range_iterator_impls.borrow_mut();
        if !impls.contains(&entry) {
            impls.push(entry);
        }
        Ok(true)
    }

    // The standard ToString witness for text is exact: String, str and their
    // shared references all erase to Blood text, whose clone is the same
    // sequence of scalars produced by Display.
    fn register_std_to_string_impl(
        &mut self,
        owner: rustc_span::def_id::DefId,
        actual: rustc_middle::ty::Ty<'tcx>,
    ) -> bool {
        if !matches!(
            self.tcx.def_path_str(owner).as_str(),
            "alloc::string::ToString" | "std::string::ToString"
        ) {
            return false;
        }
        let peeled = actual.peel_refs();
        let text = peeled.is_str()
            || peeled
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String));
        if !text {
            return false;
        }
        let mut impls = self.program.std_to_string_impls.borrow_mut();
        let entry = (owner, "str".to_string());
        if !impls.contains(&entry) {
            impls.push(entry);
        }
        true
    }

    // Register a synthesized Deref impl for a concrete standard container.
    // Returns false when the type is not one of Vec<T>, [T; N] or [T], or its
    // element type is not representable.
    fn register_std_deref_impl(
        &mut self,
        owner: rustc_span::def_id::DefId,
        actual: rustc_middle::ty::Ty<'tcx>,
    ) -> bool {
        let peeled = actual.peel_refs();
        let (implementor, element, body) = match peeled.kind() {
            rustc_middle::ty::Slice(elem) => match self.program.types.blood(*elem) {
                Ok(elem) => (format!("[{elem}]"), elem.clone(), "arg0".to_string()),
                Err(_) => return false,
            },
            rustc_middle::ty::Array(elem, _) => match self.program.types.blood(*elem) {
                Ok(elem) => (
                    self.program.types.blood(peeled).ok().unwrap_or_default(),
                    elem,
                    "arg0[..]".to_string(),
                ),
                Err(_) => return false,
            },
            rustc_middle::ty::Adt(def, args)
                if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) =>
            {
                match self.program.types.blood(args.type_at(0)) {
                    Ok(elem) => match self.program.types.blood(peeled) {
                        Ok(implementor) => (implementor, elem, "arg0[..]".to_string()),
                        Err(_) => return false,
                    },
                    Err(_) => return false,
                }
            }
            _ => return false,
        };
        if implementor.is_empty() {
            return false;
        }
        let target = format!("[{element}]");
        let mut impls = self.program.std_deref_impls.borrow_mut();
        let entry = (owner, implementor, target, body);
        if !impls.contains(&entry) {
            impls.push(entry);
        }
        true
    }

    fn deref_method(&self) -> Option<DefId> {
        let tr = self.tcx.lang_items().deref_trait()?;
        self.tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.is_method() && item.name().as_str() == "deref")
            .map(|item| item.def_id)
    }

    // A coercion through one immutable user Deref can use the actual resolved
    // implementation when both the reference and the returned text are erased
    // to owned Blood values. Only a direct shared borrow is accepted: longer
    // coercion chains may clone or otherwise observe a different value.
    pub(super) fn overloaded_text_deref(
        &mut self,
        e: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !crate::types::shared_str(self.check.expr_ty_adjusted(e)) {
            return Ok(None);
        }
        let E::AddrOf(_, hir::Mutability::Not, receiver) = e.kind else {
            return Ok(None);
        };
        let adjustments = self.check.expr_adjustments(e);
        let Some(overloaded_at) = adjustments.iter().position(|adjustment| {
            matches!(
                adjustment.kind,
                Adjust::Deref(DerefAdjustKind::Overloaded(ref overloaded))
                    if overloaded.mutbl == hir::Mutability::Not
            )
        }) else {
            return Ok(None);
        };
        if adjustments[..overloaded_at].iter().any(|adjustment| {
            !matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Builtin))
        }) || adjustments.len() != overloaded_at + 2
            || !matches!(adjustments[overloaded_at + 1].kind, Adjust::Borrow(_))
            || !adjustments[overloaded_at].target.is_str()
        {
            return Ok(None);
        }
        let self_ty = self.check.expr_ty(receiver).peel_refs();
        let overloaded_input = if overloaded_at == 0 {
            self.check.expr_ty(e).peel_refs()
        } else {
            adjustments[overloaded_at - 1].target.peel_refs()
        };
        let erase = |ty| self.tcx.erase_and_anonymize_regions(ty);
        if erase(overloaded_input) != erase(self_ty)
            || self_ty.is_str()
            || !self.program.types.snapshot_cloneable_data(self_ty)
        {
            return Ok(None);
        }
        let Some(method) = self.deref_method() else {
            return Ok(None);
        };
        let site = self.tcx.mk_args(&[self_ty.into()]);
        let (target, types) = self.resolved(method, site);
        if target == method || !target.is_local() {
            return Ok(None);
        }
        let key = self.call_key(target, types)?;
        self.invoke_instantiated(key, &[receiver], None, Some(types), None, None)
            .map(Some)
    }

    pub(super) fn param_deref_witness(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        if !self
            .check
            .expr_adjustments(receiver)
            .iter()
            .any(|adjustment| {
                matches!(
                    adjustment.kind,
                    rustc_middle::ty::adjustment::Adjust::Deref(
                        rustc_middle::ty::adjustment::DerefAdjustKind::Overloaded(_)
                    )
                )
            })
        {
            return Ok(None);
        }
        self.param_deref_witness_inner(e, receiver)
    }

    pub(super) fn param_deref_witness_inner(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let ty::Param(param) = self.check.expr_ty(receiver).peel_refs().kind() else {
            return Ok(None);
        };
        let tcx = self.tcx;
        let Some(deref_tr) = tcx.lang_items().deref_trait() else {
            return Ok(None);
        };
        if !self.program.functions[&self.key]
            .traits
            .contains(&(deref_tr, param.index))
        {
            return Ok(None);
        }
        let Some(method) = self.deref_method() else {
            return Ok(None);
        };
        let self_ty = self.check.expr_ty(receiver).peel_refs();
        let args = tcx.mk_args(&[self_ty.into()]);
        let previous = self.suppress_deref_adjust_error;
        self.suppress_deref_adjust_error = true;
        let code =
            self.call_operation_with_site(e, deref_tr, method, &[receiver], false, Some(args));
        self.suppress_deref_adjust_error = previous;
        Ok(Some(code?))
    }

    // Only inline a local, statically dispatched projection whose entire
    // body is `self`. A method named as_any can have effects or expose a
    // different object. Keep the evaluation of the receiver itself.
    fn any_projection(&self, expr: &'tcx Expr<'tcx>) -> Option<(&'tcx Expr<'tcx>, Ty<'tcx>)> {
        let tcx = self.tcx;
        match expr.kind {
            E::Cast(source, _) => {
                let ty::Ref(_, actual, hir::Mutability::Not) = *self.check.expr_ty(source).kind()
                else {
                    return None;
                };
                Some((source, actual))
            }
            E::MethodCall(_, source, [], _) => {
                let id = self.check.type_dependent_def_id(expr.hir_id)?;
                let target = self.resolve(id, expr.hir_id);
                if !target.is_local()
                    || tcx.item_name(target).as_str() != "as_any"
                    || tcx.generics_of(target).count() != 0
                {
                    return None;
                }
                let sig = normalized_signature(tcx, Key::original(target)).ok()?;
                let ty::Ref(_, actual, hir::Mutability::Not) = *sig.inputs().first()?.kind() else {
                    return None;
                };
                let body = tcx.hir_maybe_body_owned_by(target.expect_local())?;
                if let [param] = body.params
                    && let PatKind::Binding(_, key, _, None) = param.pat.kind
                    && let E::Block(block, None) = body.value.kind
                    && block.stmts.is_empty()
                    && let E::Path(hir::QPath::Resolved(_, path)) = block.expr?.kind
                    && path.res == Res::Local(key)
                    && self.check.expr_ty(source).peel_refs() == actual
                {
                    return Some((source, actual));
                }
                None
            }
            _ => None,
        }
    }

    // A field may have been selected through an implicit user Deref,
    // including inside a block evaluating the operand of an explicit cast.
    fn any_source_has_custom_deref(&self, source: &'tcx Expr<'tcx>) -> bool {
        struct Scan<'tcx> {
            tcx: TyCtxt<'tcx>,
            check: &'tcx TypeckResults<'tcx>,
            seen: HashSet<hir::HirId>,
            found: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                if self.found || !self.seen.insert(e.hir_id) {
                    return;
                }
                if self
                    .check
                    .expr_adjustments(e)
                    .iter()
                    .any(|adj| matches!(adj.kind, Adjust::Deref(DerefAdjustKind::Overloaded(_))))
                    || matches!(e.kind, E::Unary(UnOp::Deref, x) if !self.check.expr_ty(x).is_ref())
                {
                    self.found = true;
                    return;
                }
                // Inlined closures have separate bodies. A local alias can
                // also hide an adjustment in its initializer or a later write.
                if let E::Closure(closure) = e.kind {
                    self.visit_expr(self.tcx.hir_body(closure.body).value);
                    return;
                }
                if let E::Path(ref path) = e.kind
                    && let Res::Local(key) = self.check.qpath_res(path, e.hir_id)
                    && let hir::Node::Pat(pat) = self.tcx.hir_node(key)
                    && let PatKind::Binding(mode, ..) = pat.kind
                {
                    match self.tcx.parent_hir_node(key) {
                        hir::Node::LetStmt(local)
                            if mode.1.is_not()
                                && let Some(init) = local.init =>
                        {
                            self.visit_expr(init);
                        }
                        hir::Node::Param(_)
                            if mode.1.is_not()
                                && self.tcx.hir_enclosing_body_owner(key) == key.owner.def_id => {}
                        // A rebind, pattern or closure parameter can select
                        // a value from elsewhere in the enclosing function.
                        _ => self.visit_expr(self.tcx.hir_body_owned_by(key.owner.def_id).value),
                    }
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            tcx: self.tcx,
            check: self.check.raw,
            seen: HashSet::new(),
            found: false,
        };
        intravisit::Visitor::visit_expr(&mut scan, source);
        scan.found
    }

    // Fuse downcast_ref only with consumers that never expose the address.
    // The source and target are Rust types, before e.g. usize becomes u64.
    fn static_any(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        id: DefId,
        name: &str,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let (query, erased, method) = if name == "is" {
            (e, receiver, id)
        } else if let E::MethodCall(_, erased, [], _) = receiver.kind
            && let Some(method) = self.check.type_dependent_def_id(receiver.hir_id)
            && tcx.item_name(method).as_str() == "downcast_ref"
            && self.is_option_method(id)
        {
            (receiver, erased, method)
        } else {
            return Ok(None);
        };
        if tcx.crate_name(method.krate).as_str() != "core"
            || tcx.trait_of_assoc(method).is_some()
            || !dynamic(self.check.expr_ty(erased))
                .is_some_and(|tr| tcx.is_diagnostic_item(rustc_span::Symbol::intern("Any"), tr))
        {
            return Ok(None);
        }
        if !matches!(
            self.check.expr_ty(erased).kind(),
            ty::Ref(_, inner, hir::Mutability::Not) if inner.is_trait()
        ) {
            return Err("unproven Any reference".into());
        }
        let (source, actual) = self
            .any_projection(erased)
            .ok_or("unproven Any projection")?;
        let target = self
            .check
            .node_args(query.hir_id)
            .types()
            .last()
            .ok_or("Any target")?;
        for ty in [actual, target] {
            if ty.has_non_region_param()
                || ty.has_aliases()
                || ty.has_escaping_bound_vars()
                || self.program.types.borrowed(ty)
                || !self.plain_copy_data(ty)
            {
                return Err("unproven Any type".into());
            }
        }
        if self.any_source_has_custom_deref(source) {
            return Err("Any projection through custom dereference".into());
        }
        let hit = tcx.type_id_hash(actual) == tcx.type_id_hash(target);
        let code = self.expr(source)?;
        if name == "copied" && hit {
            return Ok(Some(format!(
                "{}.Some({code})",
                self.ty(self.check.expr_ty(e))?
            )));
        }
        let answer = match name {
            "copied" => format!("{}.None", self.ty(self.check.expr_ty(e))?),
            "is_none" => (!hit).to_string(),
            _ => hit.to_string(),
        };
        // Even a miss must evaluate the receiver once. Borrow non-Copy
        // places, but give temporaries like Vec::new() a typed slot.
        let operand = match source.kind {
            E::AddrOf(_, _, inner) => inner,
            _ => source,
        };
        if !self.program.types.is_copy(actual)
            && (self.check.expr_ty(operand).is_ref() || !self.temporary_match_subject(operand))
        {
            return Ok(Some(format!("(match ({code}) {{ _ => {answer} }})")));
        }
        let value = self.unique_local(format!("baAny{}", e.hir_id.local_id.as_u32()));
        Ok(Some(block(&[
            format!("let {value}: {} = {code}", self.ty(actual)?),
            answer,
        ])))
    }

    pub(super) fn bound_struct_method(
        &self,
        ty: Ty<'tcx>,
        method: DefId,
    ) -> Option<(DefId, ty::GenericArgsRef<'tcx>)> {
        let tcx = self.tcx;
        let ty::Adt(def, _) = ty.kind() else { return None };
        if !def.did().is_local() || !def.is_struct() || self.program.types.is_partial_view(ty) {
            return None;
        }
        let owner = tcx.trait_of_assoc(method)?;
        // A caller bound can hide the instance. Only recover a unique
        // local impl matching the complete receiver and all arguments.
        if !self.trait_bound_proven(owner, ty) {
            return None;
        }
        let candidates = tcx.all_local_trait_impls(());
        let mut matching = candidates.get(&owner).into_iter().flatten()
            .map(|local| local.to_def_id())
            .filter(|&imp| tcx.type_of(imp).instantiate_identity()
                .skip_normalization().ty_adt_def() == Some(*def));
        let Some(imp) = matching.next() else { return None };
        let pattern = tcx.type_of(imp).instantiate_identity().skip_normalization();
        let mut substitutions = HashMap::new();
        if matching.next().is_some()
            || tcx.impl_polarity(imp) != ty::ImplPolarity::Positive
            || !tcx.defaultness(imp).is_final()
            || !Self::match_impl_type(pattern, ty, &mut substitutions)
        {
            return None;
        }
        let Some(args) = tcx.generics_of(imp).own_params.iter()
            .map(|param| substitutions.get(&param.index).copied().map(ty::GenericArg::from))
            .collect::<Option<Vec<_>>>() else { return None };
        if tcx.type_of(imp).instantiate(tcx, tcx.mk_args(&args)).skip_normalization() != ty {
            return None;
        }
        let Some(&item) = tcx.impl_item_implementor_ids(imp).get(&method) else {
            return None;
        };
        Some((item, tcx.mk_args(&args)))
    }

    pub(super) fn structural_clone_struct(&self, ty: Ty<'tcx>) -> bool {
        let ty::Adt(def, _) = ty.kind() else {
            return false;
        };
        if !def.is_struct() || self.program.types.is_partial_view(ty) {
            return false;
        }
        let tcx = self.tcx;
        let Some(method) = tcx.lang_items().clone_fn() else {
            return false;
        };
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let target = match ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[ty.into()])) {
            Ok(Some(instance)) => instance.def_id(),
            Ok(None) => {
                let Some((item, _)) = self.bound_struct_method(ty, method) else { return false };
                item
            }
            _ => return false,
        };
        tcx.impl_of_assoc(target).is_some_and(|imp| {
            self.program.types.derived_clone(imp, method)
                || self.program.types.structural_clone_body(target)
        })
    }

    // Clone a composed immutable container by reproducing the standard
    // structural implementation. Generic leaves go through the caller's
    // Clone witness; concrete inert leaves use Blood's structural clone.
    // Every composite arm evaluates its input place once and clones its
    // fields in Rust's declaration/order-of-index order.
    fn structural_witness_clone(&mut self, value: String, ty: Ty<'tcx>, depth: u32) -> Code {
        if depth > 8 {
            return Err("nested Clone structure".into());
        }
        let inert_structural_copy = self.tcx.lang_items().clone_fn().is_some_and(|method| {
            self.program.types.cloneable_data(ty)
                && !self.handwritten_clone_in_tree(ty, method, 0, &mut HashSet::new())
        });
        match ty.kind() {
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), LangItem::Option) => {
                let payload_ty = args.type_at(0);
                let rendered = self.ty(ty)?;
                let payload = self.unique_local(format!("baClonePayload{depth}"));
                let cloned = self.structural_witness_clone(payload.clone(), payload_ty, depth + 1)?;
                Ok(format!(
                    "match {value} {{ .Some({payload}) => {rendered}.Some({cloned}), .None => {rendered}.None }}"
                ))
            }
            ty::Array(element, len) => {
                let item = self.ty(*element)?;
                if matches!(len.kind(), ty::ConstKind::Param(_)) {
                    // Symbolic arrays are embedded as length-checked vectors. A
                    // concrete caller can otherwise observe the Rust array type
                    // at a let boundary, so do not expose a clone body until that
                    // calling convention is represented end to end.
                    return Err("symbolic array Clone length".into());
                }
                let Some(count) = crate::types::array_len(self.tcx, *len) else {
                    return Err("array Clone length".into());
                };
                if count > 64 {
                    return Err("array Clone length".into());
                }
                let source = self.unique_local("baCloneArray".into());
                let mut values = Vec::new();
                for index in 0..count {
                    values.push(self.structural_witness_clone(
                        format!("{source}[{index}]"),
                        *element,
                        depth + 1,
                    )?);
                }
                Ok(block(&[
                    format!("let {source}: [{item}] = ({value})[..]"),
                    format!("[{}]", values.join(", ")),
                ]))
            }
            ty::Adt(def, args)
                if !inert_structural_copy
                    && self.tcx.is_diagnostic_item(sym::Vec, def.did())
                    && self.program.types.global_allocator(args) =>
            {
                let element = args.type_at(0);
                let item = self.ty(element)?;
                let source = self.unique_local("baCloneVec".into());
                let target = self.unique_local("baCloneVecOut".into());
                let index = self.unique_local("baCloneVecAt".into());
                let cloned = self.structural_witness_clone(
                    format!("{source}[{index}]"),
                    element,
                    depth + 1,
                )?;
                Ok(block(&[
                    format!("let {source}: [{item}] = {value}"),
                    format!("let {target}: Vec<{item}> = []"),
                    format!("for {index} in 0u64..{source}.len() {{ {target}.push({cloned}) }}"),
                    target,
                ]))
            }
            ty::Adt(def, args) if self.structural_clone_struct(ty) => {
                // A derived Clone can copy the entire record even when a
                // field has a custom Clone. Follow rustc's proof for the
                // enclosing type before dispatching to the field witnesses.
                if self.trivial_clone(ty) && self.program.types.cloneable_data(ty) {
                    return Ok(format!("({value}).clone()"));
                }
                let variant = def.non_enum_variant();
                if variant.fields.is_empty() {
                    return Err("derived unit struct Clone".into());
                }
                let rendered = self.ty(ty)?;
                let mut lines = Vec::new();
                let mut constructor = Vec::new();
                for field in &variant.fields {
                    let raw_name = self.tcx.item_name(field.did);
                    let name = crate::types::ident(raw_name.as_str());
                    let field_ty = self
                        .tcx
                        .type_of(field.did)
                        .instantiate(self.tcx, args)
                        .skip_normalization();
                    let clone = self.structural_witness_clone(
                        format!("{value}.{name}"),
                        field_ty,
                        depth + 1,
                    )?;
                    let local = self.unique_local(format!("baCloneField{depth}_{name}"));
                    lines.push(format!("let {local} = {clone}"));
                    constructor.push(format!("{name}: {local}"));
                }
                lines.push(format!("{rendered} {{ {} }}", constructor.join(", ")));
                Ok(block(&lines))
            }
            // These standard adapters have derived fieldwise Clone impls.  The
            // fields are private, but their library layout is fixed and visible
            // to rustc, so reproduce the clone instead of requiring a witness
            // for the adapter as a whole.  Binding the two Peekable results in
            // declaration order also preserves the derived impl's clone order.
            ty::Adt(def, args) if crate::types::is_std_iter_fuse(self.tcx, ty) => {
                let Some(field) = def.non_enum_variant().fields.iter().find(|field| {
                    self.tcx.item_name(field.did).as_str() == "iter"
                }) else {
                    return Err("Fuse Clone layout".into());
                };
                let field_ty = self
                    .tcx
                    .type_of(field.did)
                    .instantiate(self.tcx, args)
                    .skip_normalization();
                let cloned = self.structural_witness_clone(
                    format!("{value}.iter"),
                    field_ty,
                    depth + 1,
                )?;
                let rendered = self.ty(ty)?;
                Ok(format!("{rendered} {{ iter: {cloned} }}"))
            }
            ty::Adt(def, args) if crate::types::is_std_iter_peekable(self.tcx, ty) => {
                let mut iter_ty = None;
                let mut peeked_ty = None;
                for field in &def.non_enum_variant().fields {
                    let ty = self
                        .tcx
                        .type_of(field.did)
                        .instantiate(self.tcx, args)
                        .skip_normalization();
                    match self.tcx.item_name(field.did).as_str() {
                        "iter" => iter_ty = Some(ty),
                        "peeked" => peeked_ty = Some(ty),
                        _ => (),
                    }
                }
                let (Some(iter_ty), Some(peeked_ty)) = (iter_ty, peeked_ty) else {
                    return Err("Peekable Clone layout".into());
                };
                let serial = depth;
                let iter = self.unique_local(format!("baClonePeekIter{serial}"));
                let peeked = self.unique_local(format!("baClonePeeked{serial}"));
                let iter_clone = self.structural_witness_clone(
                    format!("{value}.iter"),
                    iter_ty,
                    depth + 1,
                )?;
                let peeked_clone = self.structural_witness_clone(
                    format!("{value}.peeked"),
                    peeked_ty,
                    depth + 1,
                )?;
                let rendered = self.ty(ty)?;
                Ok(block(&[
                    format!("let {iter} = {iter_clone}"),
                    format!("let {peeked} = {peeked_clone}"),
                    format!("{rendered} {{ iter: {iter}, peeked: {peeked} }}"),
                ]))
            }
            ty::Param(_) | ty::Alias(..) => {
                let ty = crate::types::reduce_std_iter_adapter_item_projection(self.tcx, ty);
                let owner = self.tcx.lang_items().clone_trait().ok_or("Clone trait")?;
                self.propagated_refs
                    .borrow_mut()
                    .push(ty::TraitRef::new(self.tcx, owner, [ty]));
                let witness = self.clone_witness().ok_or("Clone witness")?;
                Ok(format!("{witness}.clone_op({value})"))
            }
            // Other composed generic types (Vec<T>, user structs with T)
            // need element-wise or implementation-specific dispatch. A Blood
            // structural copy cannot stand in for those nested Clone calls.
            _ if ty.has_non_region_param() => Err("generic composite Clone leaf".into()),
            _ if self.program.types.cloneable_data(ty) && !self.handwritten_clone(ty) => {
                Ok(format!("({value}).clone()"))
            }
            _ => {
                // A concrete leaf may have user-defined Clone behavior. It
                // cannot be replaced by a bitwise copy, but it can be invoked
                // as the resolved function while preserving the same effect.
                let tcx = self.tcx;
                let method = tcx.lang_items().clone_fn().ok_or("Clone witness")?;
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                let instance = ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[ty.into()]))
                    .ok()
                    .flatten()
                    .ok_or("clone of a type with a handwritten Clone impl")?;
                if !instance.def_id().is_local() {
                    return Err("clone of a type with a handwritten Clone impl".into());
                }
                let key = self.call_key(instance.def_id(), instance.args)?;
                let function = self
                    .program
                    .functions
                    .get(&key)
                    .ok_or("clone of a type with a handwritten Clone impl")?;
                self.calls.push(crate::program::Call {
                    target: key,
                    handles_error: false,
                    origins: vec![None],
                });
                Ok(format!("{}({value})", function.name))
            }
        }
    }

    fn clone_sequence_elements(&mut self, receiver: &'tcx Expr<'tcx>, element: Ty<'tcx>) -> Code {
        let input = self.join_parts(receiver, element)?;
        let item = self.ty(element)?;
        let source = self.unique_local("baCloneSlice".into());
        let target = self.unique_local("baCloneItems".into());
        let index = self.unique_local("baCloneAt".into());
        // Clone can change the value. Read the receiver once and
        // invoke the type's operation once per element in order.
        let witness = self.clone_witness().ok_or("sequence Clone witness")?;
        Ok(block(&[
            format!("let {source}: [{item}] = {input}"),
            format!("let {target}: Vec<{item}> = []"),
            format!("for {index} in 0u64..{source}.len() {{ {target}.push({witness}.clone_op({source}[{index}])) }}"),
            target,
        ]))
    }

    fn method_inner(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let id = self
            .check
            .type_dependent_def_id(e.hir_id)
            .ok_or("unresolved method")?;
        let tcx = self.tcx;
        let name = tcx.item_name(id);
        let name = name.as_str();
        if let Some(code) = self.rand_method(e, id, receiver, args)? {
            return Ok(code);
        }
        if let Some(code) = self.clock_method(e, id, receiver, args)? {
            return Ok(code);
        }
        if tcx.trait_of_assoc(id).is_some_and(|tr| tcx.is_diagnostic_item(sym::BorrowMut, tr))
            && let ty::Adt(def, args) = self.check.expr_ty(receiver).peel_refs().kind()
            && tcx.is_diagnostic_item(sym::Vec, def.did())
            && matches!(self.check.expr_ty(e).kind(), ty::Ref(_, target, hir::Mutability::Mut)
                if *target == Ty::new_slice(tcx, args.type_at(0)))
            && Self::builtin_read(&self.check, receiver)
            && self.local_field_place(receiver)
        {
            self.helper("baVecLoan");
            return Ok(format!("baVecLoan(mut {})", self.expr(receiver)?));
        }
        if args.is_empty()
            && self.inherent_vec_method(id, &["into_flattened"])
            && let ty::Adt(def, vec_args) = self.check.expr_ty_adjusted(receiver).peel_refs().kind()
            && tcx.is_diagnostic_item(sym::Vec, def.did())
            && self.program.types.global_allocator(vec_args)
            && let ty::Array(element, width) = vec_args.type_at(0).kind()
            && let Some(zero) = scalar_default(*element)
            && !crate::types::wide_int(*element)
        {
            // Flattening scales the original capacity, including spare rows.
            // Blood grows pushes geometrically. Fill and clear an exact buffer
            // first, which is unobservable for scalar elements without Drop.
            let width = match width.kind() {
                ty::ConstKind::Param(param) => {
                    let name = type_param_name(param.name, param.index);
                    format!("BaConst_usize.value<{name}>()")
                }
                _ => {
                    let size = crate::types::array_len(tcx, *width).ok_or("flatten array width")?;
                    format!("{size}u64")
                }
            };
            let source = self.direct_value(receiver)?;
            let source = if matches!(receiver.kind, E::Path(_) | E::Field(..)) {
                format!("move {source}")
            } else {
                source
            };
            let n = e.hir_id.local_id.as_u32();
            let input = self.unique_local(format!("baFlattenInput{n}"));
            let output = self.unique_local(format!("baFlattenOutput{n}"));
            let row = self.unique_local(format!("baFlattenRow{n}"));
            let value = self.unique_local(format!("baFlattenValue{n}"));
            let vec_ty = self.ty(self.check.expr_ty_adjusted(receiver).peel_refs())?;
            let element_ty = self.ty(*element)?;
            return Ok(block(&[
                format!("let {input}: {vec_ty} = {source}"),
                format!("let {output}: Vec<{element_ty}> = Vec.filled<{element_ty}>({input}.cap() * {width}, {zero})"),
                format!("{output}.clear()"),
                format!("for {row} in move {input} {{ for {value} in {row} {{ {output}.push({value}) }} }}"),
                output,
            ]));
        }
        if self.inherent_slice_method(id, &["len", "is_empty"])
            && let Some(vector) = self.borrowed_vector(&self.check, receiver)
        {
            return Ok(format!("({}).{name}()", self.expr(vector)?));
        }
        if args.is_empty()
            && Self::inherent_lang_method(tcx, id, LangItem::MaybeUninit, &["assume_init"])
            && let ty::Adt(def, args) = self.check.expr_ty(receiver).peel_refs().kind()
            && tcx.is_lang_item(def.did(), LangItem::MaybeUninit)
            && scalar_default(args.type_at(0)).is_some()
        {
            // The payload exists exactly when a proven initialization wrote it.
            // A premature read is already Rust UB; trap rather than inventing
            // a default scalar value.
            let value = self.expr(receiver)?;
            return Ok(format!(
                "(match {value} {{ .Some(baValue) => baValue, .None => {{ assert false }} }})"
            ));
        }
        if args.is_empty()
            && Self::inherent_lang_method(
                tcx,
                id,
                crate::LangItem::FormatArguments,
                &["as_str"],
            )
        {
            // `literal` is exactly rustc's as_str result: Some for a
            // statically literal template and None once a dynamic hole exists.
            let receiver = self.expr(receiver)?;
            return Ok(format!("(({receiver}).literal).clone()"));
        }
        if args.is_empty()
            && Self::inherent_lang_method(
                tcx,
                id,
                crate::LangItem::PanicLocation,
                &["file", "line", "column"],
            )
        {
            let receiver = self.expr(receiver)?;
            let field = match name {
                "file" => "file",
                "line" => "line",
                "column" => "column",
                _ => unreachable!(),
            };
            return Ok(format!("(({receiver}).{field}).clone()"));
        }
        if let Some(code) = self.vec_peekable_method(e, receiver, args, id, name)? {
            return Ok(code);
        }
        if let Some(code) = self.sequence_cursor_constructor(e, receiver, args, id, name)? {
            return Ok(code);
        }
        if let Some(io) = self.byte_order_calls.get(&e.hir_id).cloned() {
            return self.byte_order_call(e, args, io);
        }
        if let Some(code) = self.sequence_cursor_method(e, receiver, args, id, name)? {
            return Ok(code);
        }
        // `<&[T] as IntoIterator>::into_iter` is exactly the shared slice
        // iterator. Reuse the same immutable half-open snapshot as `.iter()`;
        // owned arrays/vectors cannot reach this branch because their output
        // iterator type is not `slice::Iter`.
        if args.is_empty()
            && name == "into_iter"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::IntoIterator, tr))
            && self
                .program
                .types
                .slice_iter_element(self.check.expr_ty(e))
                .is_some()
            && let Some(code) = self.slice_iter_snapshot(e, receiver)?
        {
            return Ok(code);
        }
        if args.is_empty()
            && let Some(code) = self.peekable_peek(receiver, Some((id, name)))
        {
            return code;
        }
        if args.is_empty()
            && matches!(name, "is" | "is_some" | "is_none" | "copied")
            && let Some(code) = self.static_any(e, receiver, id, name)?
        {
            return Ok(code);
        }
        if matches!(name, "with" | "get")
            && let Some(code) = self.thread_local_call(id, receiver, args)?
        {
            return Ok(code);
        }
        if let Some(code) = self.atomic_call(e, id, receiver, args)? {
            return Ok(code);
        }
        if !self.char_cursors.is_empty()
            && args.is_empty()
            && let Some(code) = self.char_cursor_read(receiver, id, name)?
        {
            return Ok(code);
        }
        if args.is_empty()
            && let Some(code) = self.nested_to_f64(id, receiver)
        {
            return code;
        }
        if let Some((tr, target)) = self.projected_deref_read(e) {
            let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
            if self.key.args.is_none() {
                return self.call_operation(e, tr, id, &all, false);
            }
            // Once specialized, neither projection remains in the signature.
            // Resolve the implicit Deref before invoking the concrete method.
            let source = self.check.expr_ty(receiver);
            let deref = self.deref_method().ok_or("missing Deref method")?;
            let (reader, site) = self.resolved(id, self.check.node_args(e.hir_id));
            let (access, access_site) = self.resolved(deref, tcx.mk_args(&[source.into()]));
            if !reader.is_local()
                || reader == id
                || !access.is_local()
                || !self.program.types.is_copy(target)
            {
                return Err("unproven specialized deref read".into());
            }
            let key = self.call_key(access, access_site)?;
            let value =
                self.invoke_instantiated(key, &[receiver], None, Some(access_site), None, None)?;
            let key = self.call_key(reader, site)?;
            return self.invoke_instantiated(
                key,
                &all,
                None,
                Some(site),
                Some(&[&value]),
                Some((e.hir_id, e.span)),
            );
        }
        if let Some(witness) = self.param_deref_witness(e, receiver)? {
            // The method resolved on the deref target of a bounded parameter.
            // Reads through the witness view are exact; the slice identity
            // conversions `as_ref`/`as_mut` collapse because the witness
            // already yields the target data. Mutation through the view is
            // rejected by Blood and stays a TODO elsewhere.
            match (name, tcx.trait_of_assoc(id)) {
                ("as_ref", Some(_)) | ("as_mut", Some(_)) if args.is_empty() => {
                    if matches!(name, "as_mut") {
                        return Err("mutable deref witness".into());
                    }
                    return Ok(witness);
                }
                ("len", None) if args.is_empty() => {
                    return Ok(format!("({witness}).len()"));
                }
                ("is_empty", None) if args.is_empty() => {
                    return Ok(format!("({witness}).len() == 0"));
                }
                _ => {}
            }
        }
        if matches!(name, "get_mut" | "first_mut" | "last_mut")
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
        {
            let ty::Adt(option_def, option_args) = self.check.expr_ty(e).kind() else {
                return Err("mutable option element".into());
            };
            if tcx.is_lang_item(option_def.did(), LangItem::Option)
                && option_args.len() == 1
                && crate::types::mutable_unit(option_args.type_at(0))
            {
                let ty::Ref(_, element, hir::Mutability::Mut) = option_args.type_at(0).kind()
                else {
                    return Err("mutable option element".into());
                };
                let element_ty = self.program.types.blood(*element)?;
                let mut lines = Vec::new();
                let Some(base) = self.exclusive_place(receiver, &mut lines)? else {
                    return Err("mutable option receiver".into());
                };
                let mut storage_expr = receiver;
                loop {
                    while let E::DropTemps(inner) | E::Use(inner, _) = storage_expr.kind {
                        storage_expr = inner;
                    }
                    let E::MethodCall(_, inner, [], _) = storage_expr.kind else {
                        break;
                    };
                    if !self
                        .check
                        .type_dependent_def_id(storage_expr.hir_id)
                        .is_some_and(|method| tcx.item_name(method).as_str() == "as_mut")
                    {
                        break;
                    }
                    storage_expr = inner;
                }
                let base_ty = self.check.expr_ty(storage_expr).peel_refs();
                if !matches!(base_ty.kind(), ty::Slice(_) | ty::Array(..))
                    && !base_ty
                        .ty_adt_def()
                        .is_some_and(|def| tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
                {
                    return Err("mutable option receiver storage".into());
                }
                let result = match (name, args) {
                    ("first_mut", []) => format!(
                        "if {base}.len() > 0 {{ Option<[{element_ty}]>.Some({base}[0..1]) }} else {{ Option<[{element_ty}]>.None }}"
                    ),
                    ("last_mut", []) => format!(
                        "if {base}.len() > 0 {{ Option<[{element_ty}]>.Some({base}[{base}.len() - 1..{base}.len()]) }} else {{ Option<[{element_ty}]>.None }}"
                    ),
                    ("get_mut", [index]) if self.check.expr_ty(index).is_usize() => {
                        let at = self
                            .unique_local(format!("baOptionMutAt{}", e.hir_id.local_id.as_u32()));
                        lines.push(format!("let {at}: u64 = {}", self.slice_bound(index)?));
                        format!(
                            "if {at} < {base}.len() {{ Option<[{element_ty}]>.Some({base}[{at}..{at} + 1]) }} else {{ Option<[{element_ty}]>.None }}"
                        )
                    }
                    _ => return Err("mutable option access shape".into()),
                };
                lines.push(result);
                return Ok(block(&lines));
            }
        }
        if matches!(name, "unwrap" | "expect")
            && (name == "unwrap" && args.is_empty()
                || name == "expect"
                    && matches!(args, [message] if matches!(message.kind, E::Lit(..))))
            && let E::MethodCall(_, owner_expr, [index], _) = receiver.kind
            && let Some(get_mut) = self.check.type_dependent_def_id(receiver.hir_id)
            && self.tcx.crate_name(get_mut.krate).as_str() == "core"
            && self.tcx.item_name(get_mut).as_str() == "get_mut"
        {
            let receiver_ty = self.check.expr_ty(owner_expr).peel_refs();
            let element = match receiver_ty.kind() {
                ty::Array(element, _) | ty::Slice(element) => Some(*element),
                ty::Adt(def, args)
                    if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) =>
                {
                    Some(args.type_at(0))
                }
                _ => None,
            };
            let Some(element) = element else {
                return Err("get_mut unwrap receiver".into());
            };
            if wide_int(element) || !self.program.types.cloneable_data(element) {
                return Err("get_mut unwrap payload".into());
            }
            let mut setup = Vec::new();
            let Some(owner) = self.exclusive_place(owner_expr, &mut setup)? else {
                return Err("get_mut unwrap receiver place".into());
            };
            if !setup.is_empty() {
                return Err("computed get_mut unwrap receiver".into());
            }
            return Ok(format!("{owner}[{}]", self.expr(index)?));
        }
        if name == "copy_from_slice"
            && self.inherent_slice_method(id, &[name])
            && let [source_arg] = args
            && let Some((chunk, range)) = self.mutable_slice_chunk_copy_target(receiver)
        {
            let n = e.hir_id.local_id.as_u32();
            let copied = self.unique_local(format!("baCopySliceSrc{n}"));
            let at = self.unique_local(format!("baCopySliceAt{n}"));
            let mut lines = Vec::new();
            let (start, end) = if let Some(index) = range {
                if !self.partial_range(index) {
                    return Err("copy_from_slice chunk range".into());
                }
                self.checked_edit_range_with_len(index, &mut lines, &chunk.width)?
                    .ok_or("copy_from_slice chunk range")?
            } else {
                ("0u64".into(), chunk.width.clone())
            };
            let count = if start == "0u64" {
                end.clone()
            } else {
                format!("({end} - {start})")
            };
            let offset = if start == "0u64" {
                chunk.position(&at)
            } else {
                chunk.position(&format!("({start}) + {at}"))
            };
            let (len, access) = self.slice_copy_source(source_arg, &copied, &at, &mut lines)?;
            let value = self.slice_copy_value(self.check.expr_ty(receiver), access)?;
            lines.push(format!("assert {len} == {count}"));
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {count} {}",
                block(&[
                    format!("{}[{offset}] = {value}", chunk.source),
                    format!("{at} += 1"),
                ])
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if matches!(name, "push" | "push_back" | "push_front" | "insert")
            && !id.is_local()
            && args.iter().any(|arg| {
                matches!(
                    self.check.expr_ty_adjusted(arg).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                )
            })
        {
            return Err("stored mutable borrow".into());
        }
        if name == "swap"
            && let [left, right] = args
            && self.mutable_array_chunk_local(receiver).is_some()
        {
            let first = self
                .mutable_array_chunk_place(receiver, left)?
                .ok_or("mutable array chunk swap")?;
            let second = self
                .mutable_array_chunk_place(receiver, right)?
                .ok_or("mutable array chunk swap")?;
            if first == second {
                return Ok("()".into());
            }
            let n = e.hir_id.local_id.as_u32();
            let a = self.unique_local(format!("baSwapA{n}"));
            let b = self.unique_local(format!("baSwapB{n}"));
            return Ok(block(&[
                format!("let {a} = {first}"),
                format!("let {b} = {second}"),
                format!("{first} = {b}"),
                format!("{second} = {a}"),
                "()".into(),
            ]));
        }
        // A mapped Option can bind a snapshot of a borrowed Vec. A slice
        // of that local cannot outlive the arm. The indexed_vec_slice path
        // handles proven projections directly on the original owner.
        if name == "as_slice"
            && (self.inherent_vec_method(id, &["as_slice"])
                && !self.check.expr_ty(receiver).is_ref()
                && self.local_field_place(receiver)
                // A mapped payload may be a copy scoped to one match arm.
                // Function arguments, unlike callback bindings, live for
                // the whole call even when their Blood names are remapped.
                && self.place_root(receiver).is_some_and(|root| {
                    !self.bindings.contains_key(&root)
                        || (root.owner.def_id == self.id.expect_local()
                            && matches!(tcx.parent_hir_node(root), hir::Node::Param(_)))
                })
                || tcx.impl_of_assoc(id).is_some_and(|imp| {
                    matches!(tcx.type_of(imp).skip_binder().peel_refs().kind(), ty::Array(..))
                }))
        {
            let recv = self.expr(receiver)?;
            let view = self.ty(self.check.expr_ty(e).peel_refs())?;
            return Ok(format!("{{ let baAsSlice: {view} = {recv}; baAsSlice }}"));
        }
        if name == "to_vec"
            && args.is_empty()
            && let Some((key, _)) = self.array_chunks_local(receiver)
        {
            return self.materialize_array_chunks(key, receiver.hir_id);
        }
        if args.is_empty()
            && matches!(name, "len" | "is_empty")
            && matches!(self.check.expr_ty(receiver).peel_refs().kind(), ty::Adt(def, box_args) if def.is_box() && (matches!(box_args.type_at(0).kind(), ty::Slice(_)) || box_args.type_at(0).is_str()))
        {
            let len = format!("({}).len()", self.expr(receiver)?);
            return Ok(if name == "len" {
                len
            } else {
                format!("{len} == 0")
            });
        }
        if args.is_empty() && matches!(name, "len" | "is_empty") {
            // A proven whole-field Deref preserves both the slice length
            // and the absence of effects when reading a local binding.
            if self.inherent_slice_method(id, &[name])
                && let E::Path(ref path) = receiver.kind
                && self.fixed_local(receiver)
                && self.check.expr_ty_adjusted(receiver).peel_refs().is_slice()
                && let Some(field) = self.deref_vec_field(self.check.expr_ty(receiver).peel_refs(), false)
            {
                let base = self.path(receiver, path)?;
                let len = format!("{base}.{field}.len()");
                return Ok(if name == "len" { len } else { format!("({len} == 0u64)") });
            }
            if let Some(alias) = self.mutable_range_alias(receiver)
                && matches!(receiver.kind, E::Path(_))
            {
                let len = alias.length();
                return Ok(if name == "len" { len } else { format!("({len} == 0)") });
            }
            if self.inherent_slice_method(id, &[name]) {
                let mut lines = Vec::new();
                let length = if let Some(view) = self.mutable_array_view(receiver, &mut lines)? {
                    Some(view.length(false))
                } else if let Some((chunk, range)) = self.mutable_slice_chunk_copy_target(receiver) {
                    if let Some(range) = range {
                        let (start, end) = self.checked_edit_range_with_len(range, &mut lines, &chunk.width)?
                            .ok_or("chunk slice bounds")?;
                        Some(format!("({end} - {start})"))
                    } else {
                        Some(chunk.width)
                    }
                } else {
                    self.mutable_tail_view(receiver).map(|view| view.length(true))
                };
                if let Some(len) = length {
                    let result = if name == "len" { len } else { format!("({len} == 0)") };
                    if lines.is_empty() {
                        return Ok(result);
                    }
                    lines.push(result);
                    return Ok(block(&lines));
                }
            }
            if let Some((_, view)) = self.array_chunks_local(receiver) {
                return Ok(if name == "len" {
                    view.len
                } else {
                    format!("{} == 0", view.len)
                });
            }
            if let Some((base, width, _, _)) = self.direct_array_chunks_parts(receiver) {
                let len = format!("({}).len() / {width}", self.expr(base)?);
                return Ok(if name == "len" {
                    len
                } else {
                    format!("{len} == 0")
                });
            }
        }
        if name == "map_err"
            && let [conversion] = args
            && result_parts(tcx, self.check.expr_ty(e)).is_some()
            && (self.is_body_tail(e)
                || (self.program.functions[&self.key].state_input && self.result_exits.contains(&e.hir_id)))
        {
            return self.map_err_block(e, receiver, conversion);
        }
        if matches!(
            self.check.expr_ty_adjusted(receiver).kind(),
            ty::Ref(_, _, hir::Mutability::Mut)
        ) && self.box_write_place(receiver)
            && !self.erased_box_local(receiver)
        {
            return self.boxed_mut_method(e, receiver, args, id);
        }
        if name == "get"
            && args.is_empty()
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::num::NonZero::<T>::get" | "core::num::NonZero::<T>::get"
            )
            && crate::types::nonzero_primitive(tcx, self.check.expr_ty(receiver)).is_some()
        {
            return self.expr(receiver);
        }
        // ErrorKind.into() with an io::Error target is the From conversion:
        // kind preserved, Display text the pinned description.
        if name == "into"
            && args.is_empty()
            && self
                .check
                .expr_ty(receiver)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| crate::types::is_io_error_kind(tcx, def.did()))
            && self
                .check
                .expr_ty(e)
                .ty_adt_def()
                .is_some_and(|def| crate::types::is_io_error(tcx, def.did()))
        {
            let kind = self.expr(receiver)?;
            return Ok(self.io_error_from_kind(e, &kind));
        }
        // io::Error accessors read the structural pair: kind() copies the
        // Copy kind, to_string produces the stored Display text.
        if !id.is_local()
            && self
                .check
                .expr_ty(receiver)
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| crate::types::is_io_error(tcx, def.did()))
        {
            if name == "kind" && args.is_empty() {
                let recv = self.expr(receiver)?;
                return Ok(format!("({recv}).kind"));
            }
            if name == "to_string" && args.is_empty() {
                let recv = self.expr(receiver)?;
                return Ok(format!("({recv}).message.clone()"));
            }
        }
        if args.is_empty() && crate::types::cow_str(tcx, self.check.expr_ty(receiver).peel_refs()) {
            if name == "into_owned" {
                let recv = self.expr(receiver)?;
                return Ok(format!("baCowStrIntoOwned(move {recv})"));
            }
            if name == "len" {
                let recv = self.expr(receiver)?;
                return Ok(format!("({recv}).len()"));
            }
            if name == "is_borrowed" {
                self.program.functions[&self.key].cow_observed.set(true);
                let recv = self.expr(receiver)?;
                return Ok(format!("baCowStrIsBorrowed(({recv}).clone())"));
            }
            if name == "is_owned" {
                self.program.functions[&self.key].cow_observed.set(true);
                let recv = self.expr(receiver)?;
                return Ok(format!("baCowStrIsOwned(({recv}).clone())"));
            }
        }
        if args.is_empty()
            && crate::types::cow_byte_slice(tcx, self.check.expr_ty(receiver).peel_refs())
        {
            if name == "into_owned" {
                let recv = self.expr(receiver)?;
                return Ok(format!("baCowBytesIntoOwned(move {recv})"));
            }
            if name == "len" {
                let recv = self.expr(receiver)?;
                return Ok(format!("({recv}).len()"));
            }
        }
        if let Some(buf) = self.fmt_buffer()
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
        {
            if name == "field" && let Some(fields) = self.fmt_struct_fields(&buf, e)? {
                return Ok(fields);
            }
            if let Some(DebugBuilder::Struct(first)) = self.fmt_debug_builder(receiver)
                && args.is_empty()
            {
                match name {
                    "finish" => return Ok(format!("if !{first} {{ {buf}.push(\" }}\") }}")),
                    "finish_non_exhaustive" => return Ok(format!(
                        "if {first} {{ {buf}.push(\" {{ .. }}\") }} else {{ {buf}.push(\", .. }}\") }}"
                    )),
                    _ => return Err("fmt debug builder method".into()),
                }
            }
        }
        if let Some(buf) = self.fmt_buffer()
            && let Some(DebugBuilder::Map(first)) = self.fmt_debug_builder(receiver)
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
        {
            if name == "finish" && args.is_empty() {
                return Ok(format!("{buf}.push(\"}}\")"));
            }
            if name == "entry" && let [key, value] = args {
                let first = first.clone();
                // Evaluate both arguments before invoking either Debug impl.
                let mut lines = Vec::new();
                let (key_ty, key) = self.bind_debug_argument(key, &mut lines)?;
                let (value_ty, value) = self.bind_debug_argument(value, &mut lines)?;
                lines.push(format!(
                    "if {first} {{ {first} = false }} else {{ {buf}.push(\", \") }}"
                ));
                self.fmt_debug_push_typed(&buf, key_ty, key, &mut lines)?;
                lines.push(format!("{buf}.push(\": \")"));
                self.fmt_debug_push_typed(&buf, value_ty, value, &mut lines)?;
                return Ok(block(&lines));
            }
        }
        if let Some(buf) = self.fmt_buffer()
            && (name == "finish" || name.starts_with("debug_"))
        {
            let mut lines = Vec::new();
            self.fmt_debug_write(&buf, name, receiver, args, &mut lines)?;
            return Ok(block(&lines));
        }
        if let Some(buf) = self.fmt_buffer()
            && self.fmt_param_use(receiver)
        {
            if name == "write_str"
                && let [piece] = args
            {
                let piece = self.expr(piece)?;
                return Ok(format!("{{ {buf}.push({piece}) }}"));
            }
            if name == "write_fmt"
                && let [template] = args
            {
                let Some((tokens, ctors, values)) = self.fmt_parse_write(template) else {
                    return Err("fmt write shape".into());
                };
                let mut lines = Vec::new();
                self.fmt_emit(&buf, &tokens, ctors, values, &mut lines)?;
                return Ok(block(&lines));
            }
            if name == "write_char"
                && let [c] = args
            {
                let c = self.expr(c)?;
                return Ok(format!(
                    "{{ std.text.push_char(mut {buf}, std.text.Char({c})) }}"
                ));
            }
            if name == "pad"
                && let [piece] = args
            {
                // pad applies the formatter spec to the piece; with no spec
                // it is the plain text. Spec uses of the outer type stay
                // TODO because the scan does not classify pad as a write.
                let piece = self.expr(piece)?;
                return Ok(format!("{{ {buf}.push({piece}) }}"));
            }
            return Err("fmt formatter method".into());
        }
        if let Some(buf) = self.fmt_buffer()
            && name == "fmt"
            && args.len() == 1
            && self.fmt_param_use(&args[0])
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Display, tr))
        {
            // A nested forward writes the inner text in place: the buffer is
            // append-only, so pushing the inner result is the same bytes.
            let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
            if target.is_local() {
                let write = self.invoke(self.call_key(target, types)?, &[receiver], None)?;
                return Ok(format!("{{ {buf}.push({write}) }}"));
            }
            // Forwarding into an integer, bool, char or text receiver writes
            // the plain text of the value. Exact whenever the hole carries
            // no spec; a spec use of the outer type stays TODO because the
            // scan does not classify a forward as a write.
            let recv_ty = self.check.expr_ty_adjusted(receiver).peel_refs();
            let numeric = matches!(recv_ty.kind(), ty::Uint(..) | ty::Int(..))
                && !matches!(
                    recv_ty.kind(),
                    ty::Uint(rustc_middle::ty::UintTy::U128)
                        | ty::Int(rustc_middle::ty::IntTy::I128)
                );
            let value = self.expr(receiver)?;
            if numeric {
                let conv = self.fmt_int_conv(recv_ty, value)?;
                let push = if matches!(recv_ty.kind(), ty::Int(..)) {
                    "push_i64"
                } else {
                    "push_u64"
                };
                return Ok(format!("{{ std.text.{push}(mut {buf}, {conv}) }}"));
            }
            if matches!(recv_ty.kind(), ty::Bool) {
                return Ok(format!(
                    "{{ if {value} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }} }}"
                ));
            }
            if matches!(recv_ty.kind(), ty::Char) {
                return Ok(format!(
                    "{{ std.text.push_char(mut {buf}, std.text.Char({value})) }}"
                ));
            }
            if matches!(recv_ty.kind(), ty::Adt(def, _) if crate::types::is_io_error(tcx, def.did())) {
                return Ok(format!("{{ {buf}.push(({value}).message) }}"));
            }
            if recv_ty.is_str()
                || matches!(recv_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            {
                return Ok(format!("{{ {buf}.push({value}) }}"));
            }
            if let Some(text) = self.mir_display_text(target, types, value, receiver)? {
                return Ok(format!("{{ {buf}.push({text}) }}"));
            }
            return Err("fmt forward".into());
        }
        if let Some(buf) = self.fmt_buffer()
            && name == "fmt"
            && args.len() == 1
            && self.fmt_param_use(&args[0])
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Debug, tr))
        {
            let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
            if target.is_local() {
                let write = self.invoke(self.call_key(target, types)?, &[receiver], None)?;
                return Ok(format!("{{ {buf}.push({write}) }}"));
            }
            return self.fmt_debug_forward(&buf, receiver);
        }
        if name == "to_string" && args.is_empty() && {
            // Exact only for the blanket impl: a manual ToString can differ.
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let instance = ty::Instance::try_resolve(tcx, env, id, self.check.node_args(e.hir_id));
            matches!(instance, Ok(Some(i)) if !i.def_id().is_local()
                && tcx.impl_of_assoc(i.def_id()).is_some())
        } {
            // ToString's blanket impl writes self through Display into a fresh
            // buffer and returns it: exactly the Display text.
            let display = (|| {
                let tr = tcx.get_diagnostic_item(sym::Display)?;
                let fmt = tcx
                    .associated_items(tr)
                    .in_definition_order()
                    .find(|item| item.name().as_str() == "fmt")?;
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                let recv = self.check.expr_ty_adjusted(receiver).peel_refs();
                let args = tcx.mk_args(&[recv.into()]);
                let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, args).ok()??;
                Some((instance.def_id(), instance.args))
            })();
            if let Some((ftarget, ftypes)) = display
                && ftarget.is_local()
            {
                return self.invoke(self.call_key(ftarget, ftypes)?, &[receiver], None);
            }
        }
        let source = self.check.expr_ty(receiver);
        let adjusted = self.check.expr_ty_adjusted(receiver);
        let ty = if self.program.types.rc_leaf_adjustment(source, adjusted) {
            adjusted.peel_refs()
        } else {
            source.peel_refs()
        };
        let all: Vec<_> = std::iter::once(receiver).chain(args).collect();
        if matches!(name, "as_ref" | "as_mut")
            && args.is_empty()
            && tcx.trait_of_assoc(id).is_some_and(|tr| {
                tcx.is_diagnostic_item(sym::AsRef, tr) || tcx.is_diagnostic_item(sym::AsMut, tr)
            })
        {
            let slice_element = |mut ty: ty::Ty<'tcx>| {
                loop {
                    match ty.kind() {
                        ty::Ref(_, inner, _) => ty = *inner,
                        ty::Slice(element) => return Some(*element),
                        ty::Array(element, _) => return Some(*element),
                        ty::Adt(def, args) if tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                            return Some(args.type_at(0));
                        }
                        _ => return None,
                    }
                }
            };
            if name == "as_ref" {
                let output = self.check.expr_ty(e).peel_refs();
                if output.ty_adt_def().is_some_and(|def| crate::types::is_unix_os_str(tcx, def.did()))
                    && (ty.is_str() || ty == output || ty.ty_adt_def()
                        .is_some_and(|def| crate::types::is_unix_os_string(tcx, def.did())))
                {
                    return self.path_from_text(e, receiver);
                }
                let read = if output.is_str() && crate::types::cow_str(tcx, ty) {
                    Some("baCowStrRead")
                } else if matches!(output.kind(), ty::Slice(element) if *element == tcx.types.u8)
                    && crate::types::cow_byte_slice(tcx, ty)
                {
                    Some("baCowBytesRead")
                } else {
                    None
                };
                if let Some(read) = read {
                    return Ok(format!("{read}(({}).clone())", self.expr(receiver)?));
                }
            }
            let output_element = match self.check.expr_ty(e).peel_refs().kind() {
                ty::Slice(element) => Some(*element),
                _ => None,
            };
            if output_element.is_some()
                && slice_element(ty).is_some_and(|element| Some(element) == output_element)
            {
                return self.expr(receiver);
            }
        }
        if args.is_empty() && self.vec_vec_deque_conversion(id, receiver, self.check.expr_ty(e)) {
            return self.expr(receiver);
        }
        if args.is_empty() && self.primitive_conversion(id, receiver, self.check.expr_ty(e)) {
            return self.scalar_conversion(receiver, self.check.expr_ty(e));
        }
        if args.is_empty()
            && name == "into_boxed_slice"
            && !id.is_local()
            && matches!(tcx.crate_name(id.krate).as_str(), "alloc" | "std")
            && ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_diagnostic_item(sym::Vec, def.did()))
        {
            // Box<[T]> uses the same contiguous Vec representation here. The
            // exact capacity is not observable through the box interface.
            let value = self.direct_value(receiver)?;
            let value = if matches!(receiver.kind, E::Path(_) | E::Field(..)) {
                format!("move {value}")
            } else {
                value
            };
            return Ok(value);
        }
        if args.is_empty()
            && name == "into_boxed_str"
            && !id.is_local()
            && matches!(tcx.crate_name(id.krate).as_str(), "alloc" | "std")
            && ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
            && matches!(self.check.expr_ty(e).kind(), ty::Adt(def, box_args)
                if def.is_box()
                    && self.program.types.global_allocator(box_args)
                    && box_args.type_at(0).is_str())
        {
            // Box<str> is already the Blood text representation. Its spare
            // capacity cannot be observed through the box interface.
            let value = self.direct_value(receiver)?;
            let value = if matches!(receiver.kind, E::Path(_) | E::Field(..)) {
                format!("move {value}")
            } else {
                value
            };
            return Ok(value);
        }
        if args.is_empty() && self.text_conversion(id, receiver, self.check.expr_ty(e)) {
            return Ok(format!("({}).clone()", self.expr(receiver)?));
        }
        if args.is_empty() && self.path_text_conversion(id, receiver, self.check.expr_ty(e)) {
            return self.path_from_text(e, receiver);
        }
        if args.is_empty()
            && let Some(value) = self.shared_slice_conversion(id, receiver, self.check.expr_ty(e))?
        {
            return Ok(value);
        }
        if args.is_empty()
            && self
                .program
                .types
                .standard_slice_iter_constructor(id, self.check.expr_ty(e))
            && let Some(code) = self.slice_iter_snapshot(e, receiver)?
        {
            return Ok(code);
        }
        if args.is_empty()
            && name == "copied"
            && tcx.trait_of_assoc(id).is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Iterator))
            && let Some(element) = self.program.types.copied_slice_element(self.check.expr_ty(e))
            && self.program.types.slice_iter_element(self.check.expr_ty(receiver)) == Some(element)
            && self.program.types.slice_snapshot_element(element)
            && !wide_int(element)
        {
            let output = self.ty(self.check.expr_ty(e))?;
            let iter = self.expr(receiver)?;
            return Ok(format!("{output} {{ it: {iter} }}"));
        }
        if args.is_empty()
            && name == "enumerate"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Iterator))
            && self
                .program
                .types
                .enumerate_slice_iter_element(self.check.expr_ty(e))
                .is_some()
        {
            let output = self.ty(self.check.expr_ty(e))?;
            let iter = self.expr(receiver)?;
            return Ok(format!("{output} {{ iter: {iter}, count: 0u64 }}"));
        }
        if let Some(tr) = dynamic(ty)
            && !self.program.functions[&self.key].mutable_virtual_calls.contains_key(&e.hir_id)
        {
            return self.dispatch(tr, id, &all, false);
        }
        let extend = args.len() == 1 && crate::types::extend_method(tcx, id);
        if extend
            && let [source] = args
            && let ty::Adt(def, params) = ty.kind()
            && tcx.is_diagnostic_item(sym::Vec, def.did())
            && let Some(code) = self.extend_from_fuse(source, params.type_at(0), receiver)?
        {
            return Ok(code);
        }
        if name == "for_each"
            && let [callback] = args
            && tcx.trait_of_assoc(id).is_some_and(|tr| {
                !tr.is_local() && tcx.def_path_str(tr) == "rayon::iter::ParallelIterator"
            })
        {
            return self.parallel_slice_for_each(receiver, callback);
        }
        if name == "for_each"
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Iterator))
        {
            let local_impl = self
                .resolved(id, self.check.node_args(e.hir_id))
                .0
                .is_local();
            if !local_impl {
                return self.reduce(e, receiver, name, args);
            }
        }
        if name == "join"
            && let [separator] = args
            && self.itertools_default(e, id)
            && crate::types::shared_str(self.check.expr_ty(separator))
            && self.check.expr_ty(e).ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
        {
            let iterator = self.check.expr_ty(receiver);
            // join takes &mut self. Only consume a fresh adapter whose state
            // cannot be inspected through a reborrow after the call.
            if !matches!(receiver.kind, E::MethodCall(..))
                || iterator.is_ref()
                || iterator.walk().filter_map(|arg| arg.as_type()).any(|part| {
                    matches!(part.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                })
            {
                return Err("itertools join iterator state".into());
            }
            if !self.inert_slice_size_hint(iterator) {
                return Err("itertools join size hint".into());
            }
            if !self.program.types.immutable_iterator_item(iterator)
                .is_some_and(|item| self.join_text_type(item.peel_refs()))
            {
                return Err("itertools join item".into());
            }
            return self.reduce(e, receiver, name, args);
        }
        if let Some(value) = self.split_terminal(e, id, receiver, args)? {
            return Ok(value);
        }
        if let Some(code) = self.trait_operation(e, false) {
            return code;
        }
        if let Some(code) = self.str_get(e, receiver, args, id)? {
            return Ok(code);
        }
        if let Some(code) = self.slice_access(e, receiver, args, name, id)? {
            return Ok(code);
        }
        // Vec::extend is a per-element push loop: blood push copies scalars
        // and immutable strings, and cloneable data is cloned per element,
        // which matches extend exactly for data elements. The receiver must
        // be an exclusive place so the pushes land on the original vector.
        if extend
            && let [source_arg] = args
            && self.program.types.tree_map(ty)
        {
            return self.ordered_map_consume(e, Some(receiver), source_arg);
        }
        if extend && let [source_arg] = args {
            let recv_ty = ty.peel_refs();
            if recv_ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
            {
                // String's standard Extend impls accept char or &char. The
                // instantiated trait argument proves which one rustc selected;
                // both are the same scalar in Blood and copy per item.
                let node_args = self.check.node_args(e.hir_id);
                if node_args.len() < 2 || !node_args.type_at(1).peel_refs().is_char() {
                    return Err("extend element".into());
                }
                let mut setup = Vec::new();
                let Some(place) = self.exclusive_place(receiver, &mut setup)? else {
                    return Err("extend receiver".into());
                };
                let n = e.hir_id.local_id.as_u32();
                let binder = self.unique_local(format!("baItem{n}"));
                let mut item = binder.clone();
                let mut steps = Vec::new();
                let (source, _) =
                    self.pipeline(source_arg, false, &mut setup, &mut steps, &mut item)?;
                self.seal_positions(&source, &mut steps);
                steps.push(format!("std.text.push_scalar(mut {place}, {item})"));
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
                return Ok(block(&setup));
            }
            let element = match recv_ty.kind() {
                ty::Adt(def, args2) if tcx.is_diagnostic_item(sym::Vec, def.did()) => {
                    Some(args2.type_at(0))
                }
                _ => None,
            };
            let Some(element) = element else {
                return Err("extend receiver".into());
            };
            let copyable = element.is_numeric() && !wide_int(element)
                || element.is_bool()
                || element.is_char()
                || element.peel_refs().is_str();
            if !copyable && !self.program.types.cloneable_data(element) {
                return Err("extend element".into());
            }
            let mut pre = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut pre)? else {
                return Err("extend receiver".into());
            };
            // Extending a global Vec<T> with one owned scalar is one push.
            // Exclude Vec<T>: Extend<&T> and user-defined source constructors.
            if let ty::Adt(_, params) = recv_ty.kind()
                && self.program.types.global_allocator(params)
                && element.is_primitive() && !wide_int(element)
                && self.check.node_args(e.hir_id).type_at(1) == element
                && let Some((item, _)) = crate::types::extend_singleton(tcx, &self.check, id, args)
                && self.expr_local(item).is_some()
                && self.check.expr_ty(item) == element
            {
                pre.push(format!("{place}.push({})", self.value(item)?));
                return Ok(block(&pre));
            }
            let n = e.hir_id.local_id.as_u32();
            let binder = self.unique_local(format!("baItem{n}"));
            let mut item = binder.clone();
            let mut steps = Vec::new();
            let mut setup = pre;
            // Extend consumes the whole flattened iterator, so either an owned
            // fixed array or another representable finite iterator can be
            // drained after each outer item before the outer iterator is
            // polled again.
            let mut flat_source = source_arg;
            let mut flat_key = None;
            if let E::Path(ref path) = source_arg.kind
                && let Res::Local(key) = self.check.qpath_res(path, source_arg.hir_id)
                && let Some(init) = self.lazy_iterators.get(&key).copied()
            {
                flat_key = Some(key);
                flat_source = init;
            }
            if let E::MethodCall(_, outer, [f], _) = flat_source.kind
                && self.iterator_method(flat_source, "flat_map")
            {
                if let Some(key) = flat_key {
                    self.lazy_iterators.remove(&key);
                }
                let inner_output = match *self.check.expr_ty(f).kind() {
                    ty::Closure(_, parts) => parts.as_closure().sig().skip_binder().output(),
                    ty::FnDef(id, _)
                        if matches!(f.kind, E::Path(_))
                            && (id.is_local()
                                || self.program.types.imported_functions.contains(&id)) =>
                    {
                        normalized_signature(self.tcx, Key::original(id))?.output()
                    }
                    _ => return Err("flat_map extend callback".into()),
                };
                if !matches!(inner_output.kind(), ty::Array(..)) {
                    let env = ty::TypingEnv::post_analysis(tcx, self.id);
                    let method = self.check.type_dependent_def_id(flat_source.hir_id)
                        .ok_or("flat_map method")?;
                    if !self.check.expr_adjustments(outer).is_empty()
                        || super::traits::iterator_method_overridden(
                            tcx, env, method, self.check.expr_ty(outer),
                        )
                    {
                        return Err("flat_map dispatch".into());
                    }
                    // Extend consumes every flattened item, so a callback
                    // whose body is itself a representable finite iterator can
                    // be nested exactly: construct it after each outer item,
                    // drain it, then poll the outer iterator again.
                    let E::Closure(closure) = f.kind else {
                        return Err("flat_map extend output".into());
                    };
                    if self
                        .tcx
                        .closure_captures(closure.def_id)
                        .iter()
                        .any(|capture| !capture.is_by_ref())
                    {
                        return Err("flat_map extend closure capture".into());
                    }
                    let body = self.tcx.hir_body(closure.body);
                    let [param] = body.params else {
                        return Err("flat_map extend closure arity".into());
                    };
                    let Some(inner_item_ty) = super::iter::recv_item(tcx, env, inner_output) else {
                        return Err("flat_map extend iterator item".into());
                    };
                    let erased = |ty| tcx.erase_and_anonymize_regions(ty);
                    let borrowed = inner_item_ty.walk().any(|arg| {
                        arg.as_region().is_some()
                            || arg.as_type().is_some_and(|ty| ty.is_ref())
                    });
                    if erased(inner_item_ty) != erased(element)
                        || inner_item_ty.has_non_region_param()
                        || borrowed
                        || !tcx.type_is_copy_modulo_regions(env, inner_item_ty)
                        || !self.plain_copy_data(inner_item_ty)
                        || self.handwritten_clone(inner_item_ty)
                    {
                        return Err("flat_map extend iterator item".into());
                    }
                    let n = e.hir_id.local_id.as_u32();
                    let binder = self.unique_local(format!("baItem{n}"));
                    let mut item = binder.clone();
                    let mut steps = Vec::new();
                    let (source, _) =
                        self.pipeline(outer, false, &mut setup, &mut steps, &mut item)?;
                    self.seal_positions(&source, &mut steps);
                    let previous_bindings = self.bindings.clone();
                    if let Err(error) = self.bind_pattern(param.pat, &item, &mut steps) {
                        self.bindings = previous_bindings;
                        return Err(error);
                    }
                    let inner_binder = self.unique_local(format!("baFlatItem{n}"));
                    let mut inner_item = inner_binder.clone();
                    let mut inner_steps = Vec::new();
                    let inner_source = self.pipeline(
                        crate::program::strip_trivial_hir(body.value),
                        false,
                        &mut steps,
                        &mut inner_steps,
                        &mut inner_item,
                    );
                    self.bindings = previous_bindings;
                    let (inner_source, _) = inner_source?;
                    self.seal_positions(&inner_source, &mut inner_steps);
                    inner_steps.push(format!("{place}.push({inner_item})"));
                    steps.push(format!(
                        "for {inner_binder} in {inner_source} {}",
                        block(&inner_steps)
                    ));
                    setup.push(format!("for {binder} in {source} {}", block(&steps)));
                    return Ok(block(&setup));
                }
                let ty::Array(inner_element, inner_len) = inner_output.kind() else {
                    return Err("flat_map extend output".into());
                };
                let Some(width) = crate::types::array_len(tcx, *inner_len) else {
                    return Err("flat_map extend width".into());
                };
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                let erased = |ty| tcx.erase_and_anonymize_regions(ty);
                let borrowed = inner_element.walk().any(|arg| {
                    arg.as_region().is_some()
                        || arg.as_type().is_some_and(|ty| ty.is_ref())
                });
                if width == 0
                    || width > 64
                    || erased(*inner_element) != erased(element)
                    || borrowed
                    || !tcx.type_is_copy_modulo_regions(env, *inner_element)
                {
                    return Err("flat_map extend item".into());
                }
                let n = e.hir_id.local_id.as_u32();
                let binder = self.unique_local(format!("baItem{n}"));
                let mut item = binder.clone();
                let mut steps = Vec::new();
                let (source, _) =
                    self.pipeline(outer, false, &mut setup, &mut steps, &mut item)?;
                self.seal_positions(&source, &mut steps);
                let element_blood = self.ty(element)?;
                let inner = self.unique_local(format!("baFlatArray{n}"));
                let inner_at = self.unique_local(format!("baFlatArrayAt{n}"));
                let inner_item = self.unique_local(format!("baFlatArrayItem{n}"));
                let produced = self.iterator_callback(f, &[&item], &mut setup)?;
                steps.push(format!("let {inner}: [{element_blood}; {width}] = {produced}"));
                let copied_item = if matches!(inner_element.kind(), ty::Param(_)) {
                    let copy = tcx.lang_items().copy_trait().ok_or("Copy trait")?;
                    self.propagated_refs
                        .borrow_mut()
                        .push(ty::TraitRef::new(tcx, copy, [*inner_element]));
                    let witness = crate::types::trait_name(tcx, copy);
                    format!("{witness}.copy_value({inner_item})")
                } else {
                    inner_item.clone()
                };
                steps.push(format!(
                    "for {inner_at} in 0..{width} {}",
                    block(&[
                        format!("let {inner_item} = {inner}[{inner_at}]"),
                        format!("{place}.push({copied_item})"),
                    ])
                ));
                setup.push(format!("for {binder} in {source} {}", block(&steps)));
                return Ok(block(&setup));
            }
            // The opaque witness only admits iterators with the standard
            // adapter and size_hint behavior. Push each owned mapper result
            // before polling again, including when the mapper has effects.
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            if self.iterator_method(source_arg, "map")
                && !self.program.types.borrowed(element)
                && (!element.needs_drop(tcx, env)
                    || element.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String)))
                && iter::recv_item(tcx, env, self.check.expr_ty(source_arg)) == Some(element)
                && let Some(next) =
                    self.opaque_map_pipeline(source_arg, &mut setup, &mut steps, &mut item)?
            {
                steps.push(format!("{place}.push(move {item})"));
                setup.push(Self::opaque_loop(&next, &binder, &steps));
                return Ok(block(&setup));
            }
            let (source, _) =
                self.pipeline(source_arg, false, &mut setup, &mut steps, &mut item)?;
            self.seal_positions(&source, &mut steps);
            let push_item = if copyable {
                item.clone()
            } else {
                format!("({item}).clone()")
            };
            steps.push(format!("{place}.push({push_item})"));
            setup.push(format!("for {binder} in {source} {}", block(&steps)));
            return Ok(block(&setup));
        }
        if tcx.trait_of_assoc(id).is_some_and(|tr| {
            tcx.is_lang_item(tr, LangItem::Iterator)
                || (matches!(name, "rfind" | "next_back" | "nth_back" | "rfold")
                    && tcx.crate_name(tr.krate).as_str() == "core"
                    && tcx.item_name(tr).as_str() == "DoubleEndedIterator")
                || (name == "len"
                    && (self.program.types.slice_iter_element(ty).is_some()
                        || self.program.types.copied_slice_element(ty).is_some()
                        || self.program.types.enumerate_slice_iter_element(ty).is_some())
                    && tcx.crate_name(tr.krate).as_str() == "core"
                    && tcx.item_name(tr).as_str() == "ExactSizeIterator")
        }) {
            let raw_args = self.check.node_args(e.hir_id);
            let self_ty = raw_args.type_at(0);
            let hidden = crate::types::reveal_local_iterators_deep(tcx, self_ty, 0);
            let iterator_args = if hidden == self_ty {
                raw_args
            } else {
                tcx.mk_args_from_iter(std::iter::once(hidden.into()).chain(raw_args.iter().skip(1)))
            };
            let iterator_next = tcx
                .opt_associated_item(id)
                .and_then(|item| item.trait_item_def_id())
                .unwrap_or(id);
            if tcx.is_lang_item(iterator_next, LangItem::IteratorNext)
                && let Some(tr) = tcx.trait_of_assoc(id)
                && let Some(self_ty) = iterator_args.get(0).and_then(|arg| arg.as_type())
                && matches!(self_ty.peel_refs().kind(), ty::Param(_))
                && self.trait_bound_proven(tr, self_ty)
            {
                return self.call_operation_with_site(
                    e,
                    tr,
                    id,
                    &all,
                    false,
                    Some(iterator_args),
                );
            }
            let (iterator_target, iterator_types) = self.resolved(id, iterator_args);
            if !iterator_target.is_local() {
                let reduced = self.reduce(e, receiver, name, args);
                if reduced.is_ok() {
                    return reduced;
                }
                if let Ok(Some(code)) =
                    self.external_mir_call(iterator_target, iterator_types, e, &all)
                {
                    return Ok(code);
                }
                if let Ok(Some(code)) =
                    self.external_mir_mut_call(iterator_target, iterator_types, e, &all)
                {
                    return Ok(code);
                }
                return reduced;
            }
        }
        if name == "into"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Into, tr))
            && ty.is_str()
            && self
                .check
                .expr_ty(e)
                .ty_adt_def()
                .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
        {
            return Ok(format!("({}).clone()", self.expr(receiver)?));
        }
        // Into::into resolving to a crate-local From impl calls the user's
        // conversion directly — same value, same effects as Rust.
        if name == "into"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Into, tr))
        {
            let source = self.check.expr_ty_adjusted(receiver);
            if let Some(target) = local_from_key(tcx, source, self.check.expr_ty(e))
                && let Some(function) = self.program.functions.get(&target)
            {
                let fname = function.name.clone();
                let recv = self.expr(receiver)?;
                self.calls.push(crate::program::Call {
                    target,
                    handles_error: false,
                    origins: vec![None],
                });
                return Ok(format!("{fname}({recv})"));
            }
        }
        // Clone::clone on representable data. A handwritten local impl is
        // user code with its own effects, so it is invoked as a function.
        // A derived impl clones field by field; when no type in the tree
        // has a handwritten Clone, that recursion is exactly Blood's deep
        // structural clone.
        if name == "clone"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Clone))
            && self.check.expr_ty(receiver).peel_refs() == ty
        {
            if ty.ty_adt_def().is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
                && self.check.expr_ty(e) == ty
                && let Some((slot, init)) = self.optional_initializer(receiver)
                && self.program.types.option_payload(self.check.expr_ty(slot).peel_refs()) == Some(ty)
                && self.local_field_place(slot)
                && matches!(init.kind, E::Closure(c) if tcx.closure_captures(c.def_id).is_empty())
            {
                // Run the entire initializer only for None, then clone the stored string.
                let place = self.expr(slot)?;
                let mut lines = Vec::new();
                let value = self.closure(init, &[], &mut lines)?;
                lines.push(format!("{place} = Option<str>.Some({value})"));
                let payload = self.unique_local(format!("baCached{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("if !{place}.is_some() {}", block(&lines)),
                    format!("match {place} {{ .Some({payload}) => {payload}.clone(), .None => {{ assert false }} }}"),
                ]));
            }
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            // Cloning slice::Iter copies the two cursor positions and
            // shares the immutable data without calling the element's Clone.
            if let Some(element) = self.program.types.slice_iter_element(ty)
                && matches!(element.kind(), ty::Param(_))
                && tcx.type_is_copy_modulo_regions(env, element)
                && self.check.expr_ty(e) == ty
            {
                return Ok(format!("({}).clone()", self.expr(receiver)?));
            }
            let inert_structural_copy = self.program.types.cloneable_data(ty)
                && !self.handwritten_clone_in_tree(ty, id, 0, &mut HashSet::new());
            if let ty::Adt(def, params) = ty.kind()
                && tcx.is_diagnostic_item(sym::Vec, def.did())
                && self.program.types.global_allocator(params)
                && matches!(params.type_at(0).kind(), ty::Param(_))
                && self.check.expr_ty(e) == ty
            {
                return self.clone_sequence_elements(receiver, params.type_at(0));
            }
            if !inert_structural_copy
                && let ty::Adt(def, params) = ty.kind()
                && tcx.is_diagnostic_item(sym::Vec, def.did())
                && self.program.types.global_allocator(params)
                && self.check.expr_ty(e) == ty
            {
                if !self.update_place(receiver) {
                    return Err("clone of a temporary vector".into());
                }
                let source = self.expr(receiver)?;
                return self.structural_witness_clone(source, ty, 0);
            }
            // Preserve calls to local handwritten implementations when their
            // generic fields have their own representation-preserving Clone.
            let instance = ty::Instance::try_resolve(tcx, env, id, tcx.mk_args(&[ty.into()]))
                .ok()
                .flatten();
            let local_clone = instance.filter(|instance| {
                instance.def_id().is_local()
                    && !self.program.types.is_partial_view(ty)
                    && tcx.impl_of_assoc(instance.def_id())
                        .is_some_and(|imp| !tcx.is_automatically_derived(imp))
            });
            // std's Option and array Clone implementations are structural:
            // each payload/element clone happens in order, and only for an
            // occupied Option. Reproduce that structure recursively so nested
            // generic options and const-length arrays use the leaf witness.
            if ((matches!(ty.kind(), ty::Adt(def, _) if tcx.is_lang_item(def.did(), LangItem::Option))
                || matches!(ty.kind(), ty::Array(..)))
                || ((!inert_structural_copy || (ty.has_non_region_param() && local_clone.is_none()))
                    && (self.structural_clone_struct(ty)
                        || crate::types::is_std_iter_fuse(tcx, ty)
                        || crate::types::is_std_iter_peekable(tcx, ty))))
                && self.check.expr_ty(e) == ty
            {
                if (self.structural_clone_struct(ty)
                    || crate::types::is_std_iter_fuse(tcx, ty)
                    || crate::types::is_std_iter_peekable(tcx, ty))
                    && !self.update_place(receiver)
                {
                    return Err("structural Clone requires a stable receiver".into());
                }
                let source = self.expr(receiver)?;
                return self.structural_witness_clone(source, ty, 0);
            }
            if let Some(instance) = local_clone {
                return self.invoke_instantiated(
                    self.call_key(instance.def_id(), instance.args)?,
                    &[receiver],
                    None,
                    Some(instance.args),
                    None,
                    None,
                );
            }
            // A partial view omits part of the Rust value. Cloning only the
            // represented view is exact only when the selected Clone instance
            // is a fieldwise structural clone and every field clone, including
            // the omitted ones, is itself effect-free structural/copying.
            // The representationally empty constructor domain alone is not a
            // proof: views may arrive from elsewhere and a handwritten impl
            // can carry the automatically_derived attribute.
            let exact = if self.program.types.is_partial_view(ty) {
                self.partial_view_clone_exact(ty, id, 0, &mut HashSet::new(), false)
                    || self.private_empty_slot(receiver)
            } else {
                self.program.types.cloneable_data(ty)
                    && !self.handwritten_clone_in_tree(ty, id, 0, &mut HashSet::new())
            };
            if exact {
                return Ok(format!("({}).clone()", self.expr(receiver)?));
            }

            return Err("clone of a type with a handwritten Clone impl".into());
        }
        let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
        if self.program.functions.contains_key(&Key::original(target)) || target.is_local() {
            if target.is_local()
                && all.len() == 2
                && self.inline_dynamic_argument(target, all[1])
                && let Some(code) = self.inline_mir_call(target, types, e, &all)?
            {
                return Ok(code);
            }
            return self.invoke_at(e, target, types, &all);
        }
        if ty.is_floating_point()
            && args.is_empty()
            && matches!(
                name,
                "is_sign_negative"
                    | "is_sign_positive"
                    | "is_nan"
                    | "is_infinite"
                    | "is_finite"
                    | "is_subnormal"
                    | "is_normal"
            )
            && let Some(imp) = tcx.impl_of_assoc(id)
            && matches!(tcx.def_kind(imp), DefKind::Impl { of_trait: false })
            && tcx.type_of(imp).instantiate_identity().skip_normalization() == ty
        {
            return self.float_class(ty, receiver, name);
        }
        if ty.is_floating_point()
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && let Some(code) = self.float_method(e, ty, receiver, name, args, id)
        {
            return code;
        }
        if name == "contains"
            && let [value] = args
            && let ty::Adt(def, _) = ty.kind()
            && (tcx.is_lang_item(def.did(), LangItem::Range)
                || tcx.is_lang_item(def.did(), LangItem::RangeInclusiveStruct))
        {
            return self.range_contains(receiver, value);
        }
        if self.inherent_slice_method(id, &["partition_point", "binary_search"])
            && let [argument] = args
        {
            return if name == "partition_point" {
                self.partition_point(e, receiver, argument)
            } else {
                self.binary_search(e, receiver, argument)
            };
        }
        if let ty::Array(element, _) = *ty.kind()
            && name == "map"
            && let [callback] = args
            && !self.check.expr_ty_adjusted(receiver).is_ref()
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
        {
            return self.array_map(e, Some(receiver), element, callback);
        }
        if ty.is_char()
            && args.is_empty()
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && let Some(helper) = match name {
                "len_utf8" => Some("baCharWidth"),
                _ => crate::helpers::char_predicate(name).map(|(helper, _)| helper),
            }
        {
            self.helper(helper);
            return Ok(format!("{helper}({})", self.expr(receiver)?));
        }
        // char::encode_utf8 writes the scalar's UTF-8 bytes into the caller's
        // buffer and panics before writing when it is too short. Blood text is
        // immutable, so the result is an owned snapshot of those bytes; write
        // the prefix back for a simple local buffer. A temporary buffer is
        // dropped unobserved and needs no writeback.
        if ty.is_char()
            && name == "encode_utf8"
            && let [buffer] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
        {
            let buffer_ty = self.check.expr_ty(buffer).peel_refs();
            let element = match buffer_ty.kind() {
                ty::Array(element, _) | ty::Slice(element) => *element,
                _ => return Err("encode_utf8 buffer".into()),
            };
            if element != tcx.types.u8 {
                return Err("encode_utf8 buffer".into());
            }
            if !matches!(self.check.expr_ty_adjusted(e).kind(), ty::Ref(_, inner, hir::Mutability::Not) if inner.is_str()) {
                return Err("mutable utf8 result alias".into());
            }
            let mut buffer_place = buffer;
            loop {
                match buffer_place.kind {
                    E::DropTemps(inner) | E::Use(inner, _) => buffer_place = inner,
                    _ => break,
                }
            }
            let E::AddrOf(_, hir::Mutability::Mut, buffer_inner) = buffer_place.kind else {
                return Err("encode_utf8 buffer temporary".into());
            };
            let writeback = match buffer_inner.kind {
                E::Path(ref path) if matches!(self.check.qpath_res(path, buffer_inner.hir_id), Res::Local(_))
                    && matches!(self.check.expr_ty(buffer_inner).kind(), ty::Array(..)) => true,
                // Only a fresh array can be discarded without a store.
                E::Array(..) | E::Repeat(..) | E::Block(..)
                    if matches!(self.check.expr_ty(buffer_inner).kind(), ty::Array(..)) => false,
                _ => return Err("encode_utf8 buffer writeback".into()),
            };
            let n = e.hir_id.local_id.as_u32();
            let scalar = self.unique_local(format!("baEncodeScalar{n}"));
            let text = self.unique_local(format!("baEncodeText{n}"));
            let bytes = self.unique_local(format!("baEncodeBytes{n}"));
            let index = self.unique_local(format!("baEncodeIndex{n}"));
            let target = self.expr(buffer)?;
            let mut lines = vec![
                format!("let {scalar}: u32 = {}", self.expr(receiver)?),
                format!("let {text}: str = std.text.from_scalar({scalar})"),
                format!("let {bytes}: [u8] = {{ let x: [u8] = {text}; x }}"),
                format!("assert {bytes}.len() <= ({target}).len()"),
            ];
            if writeback {
                lines.push(format!("let {index}: u64 = 0"));
                lines.push(format!(
                    "while {index} < {bytes}.len() {{ {target}[{index}] = {bytes}[{index}]
{index} += 1 }}"
                ));
            }
            lines.push(text);
            return Ok(block(&lines));
        }
        // char::to_digit folds the three digit ranges exactly like core:
        // values below the radix in their class, letters case-insensitive,
        // everything else None. The radix is asserted in 2..=36 because
        // core panics outside that range; receiver and radix evaluate in
        // source order before the check.
        if ty.is_char()
            && name == "to_digit"
            && let [radix] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
        {
            if !self.check.expr_ty(radix).peel_refs().is_integral() {
                return Err("to_digit radix".into());
            }
            let radix_ty = self.check.expr_ty(radix).peel_refs();
            let radix_raw = self.expr(radix)?;
            let radix_code = if radix_ty == tcx.types.u32 {
                radix_raw
            } else {
                format!("({radix_raw}).to_u32()")
            };
            let n = e.hir_id.local_id.as_u32();
            let c = self.unique_local(format!("baDigitC{n}"));
            let r = self.unique_local(format!("baDigitR{n}"));
            let v = self.unique_local(format!("baDigitV{n}"));
            return Ok(block(&[
                format!("let {c}: u32 = {}", self.expr(receiver)?),
                format!("let {r}: u32 = {radix_code}"),
                format!("assert {r} >= 2 && {r} <= 36"),
                format!(
                    "let {v}: u32 = if {c} >= 48u32 && {c} <= 57u32 {{ {c} - 48u32 }} else if {c} >= 97u32 && {c} <= 122u32 {{ {c} - 97u32 + 10u32 }} else if {c} >= 65u32 && {c} <= 90u32 {{ {c} - 65u32 + 10u32 }} else {{ 4294967295u32 }}"
                ),
                format!("if {v} < {r} {{ Option<u32>.Some({v}) }} else {{ Option<u32>.None }}"),
            ]));
        }
        if (ty.is_char() || ty == tcx.types.u8)
            && args.is_empty()
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "core"
            && tcx.trait_of_assoc(id).is_none()
            && let Some(predicate) = ascii_predicate(name)
        {
            let value = self.unique_local(format!("baAscii{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[
                format!("let {value}: {} = {}", self.ty(ty)?, self.expr(receiver)?),
                ascii_ranges(&value, predicate),
            ]));
        }
        if let Some(integer) = self.integer_impl(id) {
            return self.integer(e, integer, id, receiver, args);
        }
        if wide_int(ty) && self.wide_ord_method(id, name) {
            return self.wide_method(receiver, name, args, id, e.hir_id);
        }
        if matches!(name, "min" | "max" | "cmp")
            && let [right] = args
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Ord, tr))
        {
            return self.ordered_pair(e, name, receiver, right);
        }
        if name == "partial_cmp"
            && let [right] = args
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::PartialOrd, tr))
        {
            return self.partial_ordered_pair(e, receiver, right);
        }
        if name == "clamp"
            && let [low, high] = args
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(sym::Ord, tr))
            && ty.is_integral()
            && self.check.expr_ty(e) == ty
        {
            let mapped = self.ty(ty)?;
            let suffix = e.hir_id.local_id.as_u32();
            let value = self.unique_local(format!("baClamp{suffix}"));
            let lo = self.unique_local(format!("baLower{suffix}"));
            let hi = self.unique_local(format!("baUpper{suffix}"));
            return Ok(block(&[
                format!("let {value}: {mapped} = {}", self.expr(receiver)?),
                format!("let {lo}: {mapped} = {}", self.expr(low)?),
                format!("let {hi}: {mapped} = {}", self.expr(high)?),
                format!("assert {lo} <= {hi}"),
                format!(
                    "if {value} < {lo} {{ {lo} }} else if {value} > {hi} {{ {hi} }} else {{ {value} }}"
                ),
            ]));
        }
        if name == "unwrap_or_default"
            && args.is_empty()
            && let Some((payload, error)) = result_parts(tcx, ty)
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|owner| {
                result_parts(tcx, tcx.type_of(owner).skip_binder()).is_some()
            })
        {
            // Err is discarded. Keep custom destructors and borrowed payloads
            // outside the value representation and evaluate the receiver once.
            if !self.program.types.cloneable_data(error)
                || self.program.types.borrowed(payload)
            {
                return Err("observable Result default".into());
            }
            let default = self.derived_default(payload).ok_or("Result custom Default")?;
            let ty = self.ty(payload)?;
            let captured = self.capture_result(receiver)?;
            let result = self.unique_local(format!("baDefault{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[
                format!("let {result}: {ty} = match {captured} {{ .Ok(v) => v, .Err(_) => {default} }}"),
                result,
            ]));
        }
        // Result::unwrap_or_else with an inline closure. The receiver is
        // captured first, so its effects happen once before the match. map,
        // map_err, and_then and or_else produce a Result value, which has no
        // Blood expression, and stay TODO.
        if name == "unwrap_or_else"
            && let [callback] = args
            && let Some((payload, error)) = result_parts(tcx, ty)
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            let representable = |ty: Ty<'tcx>| {
                self.program.types.cloneable_data(ty) || ty.is_primitive() || ty.is_str()
            };
            if !representable(payload) || !representable(error) {
                return Err("non-cloneable or borrowed Result callback".into());
            }
            let captured = self.capture_result(receiver)?;
            let suffix = e.hir_id.local_id.as_u32();
            let subject = self.unique_local(format!("baResult{suffix}"));
            let value = self.unique_local(format!("baValue{suffix}"));
            let failed = self.unique_local(format!("baError{suffix}"));
            let mut lines = vec![format!("let {subject} = {captured}")];
            let body = self.closure(callback, &[&failed], &mut lines)?;
            lines.push(format!(
                "match {subject} {{ .Ok({value}) => {value}, .Err({failed}) => {body} }}"
            ));
            return Ok(block(&lines));
        }
        // <[u8; N] as TryFrom<&[u8]>> copies the elements; try_into errors
        // unless the slice length is exactly N. Result::ok returns None
        // on mismatch, whereas unwrap and expect assert the length. The
        // slice is materialized first, so its own bounds panics precede the
        // length check exactly as in Rust.
        // A literal expect message has no observable evaluation. Resolve
        // both methods so a local extension trait cannot masquerade as a copy.
        if (matches!(name, "unwrap" | "ok") && args.is_empty()
            || name == "expect" && matches!(args, [message] if matches!(message.kind, E::Lit(_))))
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|owner| {
                result_parts(tcx, tcx.type_of(owner).skip_binder()).is_some()
            })
            && let E::MethodCall(_, conv_receiver, [], _) = receiver.kind
            && let Some(conversion) = self.check.type_dependent_def_id(receiver.hir_id)
            && tcx.trait_of_assoc(conversion).is_some_and(|tr| tcx.is_diagnostic_item(sym::TryInto, tr))
            && let Some((payload, _)) = result_parts(tcx, ty)
            && let ty::Array(elem, len) = payload.kind()
            && (elem.is_numeric() && !wide_int(*elem) || elem.is_bool() || elem.is_char())
            && let Some(count) = crate::types::array_len(tcx, *len)
            && count <= 64
        {
            let source_ty = self.check.expr_ty(conv_receiver).peel_refs();
            let vec_source = matches!(source_ty.kind(), ty::Adt(def, params)
                if tcx.is_diagnostic_item(sym::Vec, def.did())
                    && params.type_at(0) == *elem
                    && self.program.types.global_allocator(params));
            if !vec_source
                && !matches!(source_ty.kind(), ty::Slice(inner) | ty::Array(inner, _) if inner == elem)
            {
                return Err("try_into array source".into());
            }
            let source = match self.slice_source(conv_receiver)? {
                Some(source) => source,
                None => self.expr(conv_receiver)?,
            };
            let suffix = e.hir_id.local_id.as_u32();
            let held = self.unique_local(format!("baTrySlice{suffix}"));
            let elements: Vec<String> =
                (0..count).map(|i| format!("{held}[{i}].clone()")).collect();
            let array = format!("[{}]", elements.join(", "));
            let mut lines = vec![format!("let {held} = {source}")];
            if name == "ok" {
                let option = self.ty(self.check.expr_ty(e))?;
                lines.push(format!(
                    "if {held}.len() == {count} {{ {option}.Some({array}) }} else {{ {option}.None }}"
                ));
            } else {
                lines.push(format!("assert {held}.len() == {count}"));
                lines.push(array);
            }
            return Ok(block(&lines));
        }
        // The standard String writer cannot fail for primitive formatters.
        // Keep the receiver a local place so evaluating it has no effects.
        if name == "unwrap"
            && args.is_empty()
            && result_parts(tcx, ty).is_some()
            && tcx.impl_of_assoc(id).is_some()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
            && let E::MethodCall(_, buffer, [template], _) = receiver.kind
            && let Some(write) = self.check.type_dependent_def_id(receiver.hir_id)
            && tcx.item_name(write).as_str() == "write_fmt"
            && let Some(owner) = tcx.trait_of_assoc(write)
            && tcx.crate_name(owner.krate).as_str() == "core"
            && matches!(tcx.def_path_str(owner).as_str(), "core::fmt::Write" | "std::fmt::Write")
            && let buffer_place = {
                let mut place = buffer;
                while let E::AddrOf(_, hir::Mutability::Mut, next) = place.kind {
                    place = next;
                }
                place
            }
            && let E::Path(ref path) = buffer_place.kind
            && matches!(self.check.qpath_res(path, buffer_place.hir_id), Res::Local(_))
            && self.check.expr_ty(buffer_place).ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String))
            && let Some((tokens, ctors, values)) = self.fmt_parse_write(template)
            && values.values.iter().all(|v| {
                let ty = self.check.expr_ty(v).peel_refs();
                ty.is_integral() || ty.is_bool() || self.join_text_type(ty)
                    || matches!(ty.kind(), ty::Param(_) | ty::Alias(..))
            })
        {
            let buf = self.expr(buffer_place)?;
            let mut lines = Vec::new();
            self.fmt_emit(&buf, &tokens, ctors, values, &mut lines)?;
            lines.push("()".into());
            return Ok(block(&lines));
        }
        // Unwrapping an integer `TryFrom` conversion is a range assert followed
        // by the conversion. The input is materialized before the assert, so
        // panics in the input keep Rust's order. Only a literal expect
        // message can be omitted without losing its evaluation effects.
        let integer_expect =
            name == "expect" && matches!(args, [message] if matches!(message.kind, E::Lit(_)));
        if (name == "unwrap" && args.is_empty() || integer_expect)
            && let Some((payload, _)) = result_parts(tcx, ty)
            && payload.is_integral()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            if let E::Call(fun, [value]) = receiver.kind
                && matches!(fun.kind, E::Path(_))
                && let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
                && tcx
                    .trait_of_assoc(callee)
                    .is_some_and(|tr| {
                        tcx.is_diagnostic_item(sym::TryFrom, tr)
                            || tcx.is_diagnostic_item(sym::TryInto, tr)
                    })
            {
                return self.integer_try_from_unwrap(value, payload);
            }
            if let E::MethodCall(_, value, [], _) = receiver.kind
                && let Some(callee) = self.check.type_dependent_def_id(receiver.hir_id)
                && tcx
                    .trait_of_assoc(callee)
                    .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryInto, tr))
            {
                return self.integer_try_from_unwrap(value, payload);
            }
        }
        // Result::unwrap/expect are exact through the existing Option
        // machinery: `(try r).ok()` keeps the success payload and drops the
        // error, which unwrap only ever uses for the unobservable panic
        // message. The expect message is an argument evaluated before the
        // call, so it is materialized first; a literal has no effects and
        // the evaluation is omitted for those, matching the exactness of
        // the Option expect path below. Only fallible calls can capture;
        // a stored Result stays TODO.
        if matches!(name, "unwrap" | "expect")
            && args.len() == usize::from(name == "expect")
            && result_parts(tcx, ty).is_some()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            let value = (|| -> Result<String, String> {
                // Evaluation order is exact: the receiver first, then the
                // expect message, then the match. A literal message has no
                // effects and needs no evaluation.
                let Some((payload, _)) = result_parts(tcx, ty) else {
                    return Err("not a Result".into());
                };
                let expect_message = name == "expect" && !matches!(args[0].kind, E::Lit(_));
                if !expect_message
                    && let Some(parsed) = self
                        .parse_number(receiver)?
                        .or(self.parse_radix(receiver)?)
                        .or(self.utf8_text(receiver)?)
                {
                    return self.unwrap_option(payload, &parsed);
                }
                let captured = self.capture_result(receiver)?;
                if !expect_message {
                    return self.unwrap_option(payload, &format!("({captured}).ok()"));
                }
                let suffix = e.hir_id.local_id.as_u32();
                let held = self.unique_local(format!("baExpectHeld{suffix}"));
                let msg = self.unique_local(format!("baExpectMsg{suffix}"));
                let message = self.expr(&args[0])?;
                let inner = self.unwrap_option(payload, &format!("({held}).ok()"))?;
                let inner = inner
                    .strip_prefix('(')
                    .and_then(|x| x.strip_suffix(')'))
                    .unwrap_or(&inner)
                    .to_string();
                Ok(block(&[
                    format!("let {held} = {captured}"),
                    format!("let {msg} = {message}"),
                    inner,
                ]))
            })();
            if let Ok(code) = value {
                return Ok(code);
            }
        }
        if name == "ok"
            && result_parts(tcx, ty).is_some()
            && let E::Call(fun, [key]) = receiver.kind
            && let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
            && !callee.is_local()
            && tcx.def_path_str(callee) == "std::env::var"
        {
            self.effects.needs.insert("std.sys.Env".into());
            return self.with_callee(fun, |lower| {
                Ok(format!("std.sys.Env.var({})", lower.expr(key)?))
            });
        }
        let adt = ty.ty_adt_def().map(|def| def.did());
        if let [index] = args
            && self.table_read(e)
        {
            return Ok(format!("{}[{}]", self.expr(receiver)?, self.expr(index)?));
        }
        // Numeric parsers already expose an Option. A non-capturing
        // predicate runs on success only and cannot observe the parse error.
        if name == "is_ok_and"
            && let [callback] = args
            && matches!(callback.kind, E::Closure(c) if tcx.closure_captures(c.def_id).is_empty())
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
            && result_parts(tcx, ty).is_some()
            && let Some(parsed) = self.parse_number(receiver)?.or(self.parse_radix(receiver)?)
        {
            let payload = self.unique_local(format!("baParsed{}", e.hir_id.local_id.as_u32()));
            let mut lines = Vec::new();
            let body = self.closure(callback, &[&payload], &mut lines)?;
            lines.push(format!("match {parsed} {{ .Some({payload}) => {body}, .None => false }}"));
            return Ok(block(&lines));
        }
        // Result predicates discard the parse error and only inspect the tag.
        if matches!(name, "is_ok" | "is_err")
            && args.is_empty()
            && result_parts(tcx, ty).is_some()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
            && let Some(parsed) = self
                .parse_number(receiver)?
                .or(self.parse_radix(receiver)?)
                .or(self.utf8_text(receiver)?)
        {
            let predicate = if name == "is_ok" {
                "is_some"
            } else {
                "is_none"
            };
            return Ok(format!("({parsed}).{predicate}()"));
        }
        if matches!(name, "is_ok" | "is_err")
            && args.is_empty()
            && let Some((dest, _)) = result_parts(tcx, ty)
            && dest.is_integral()
            && let E::Call(fun, [value]) = receiver.kind
            && self.check.expr_ty(value).is_integral()
            && let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
            && let Some(tr) = tcx.trait_of_assoc(callee)
            && tcx.is_diagnostic_item(sym::TryFrom, tr)
        {
            let fits = self.with_callee(fun, |lower| lower.integer_fits(value, dest))?;
            return Ok(if name == "is_err" {
                format!("!({fits})")
            } else {
                fits
            });
        }
        if name == "ok" && args.is_empty() && result_parts(tcx, ty).is_some() {
            // An integer try_from/try_into feeding .ok() drops the error: the
            // conversion lowers directly to the Option with exact semantics.
            if let Some((dest, _)) = result_parts(tcx, ty)
                && dest.is_integral()
            {
                let output = self.check.expr_ty(e);
                if let E::Call(fun, [value]) = receiver.kind
                    && self.check.expr_ty(value).is_integral()
                    && let ty::FnDef(callee, _) = *self.check.expr_ty(fun).kind()
                    && tcx
                        .trait_of_assoc(callee)
                        .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryFrom, tr))
                {
                    return self
                        .with_callee(fun, |lower| lower.integer_try_from_ok(value, dest, output));
                }
                if let E::MethodCall(conv, value, [], _) = receiver.kind
                    && conv.ident.name.as_str() == "try_into"
                    && self.check.expr_ty(value).is_integral()
                    && self
                        .check
                        .type_dependent_def_id(receiver.hir_id)
                        .and_then(|callee| tcx.trait_of_assoc(callee))
                        .is_some_and(|tr| tcx.is_diagnostic_item(sym::TryInto, tr))
                {
                    return self.integer_try_from_ok(value, dest, output);
                }
            }
            if let Some(code) = self.parse_number(receiver)? {
                return Ok(code);
            }
            if let Some(code) = self.parse_radix(receiver)? {
                return Ok(code);
            }
            if let Some(code) = self.read_text(receiver)? {
                return Ok(code);
            }
        }
        if name == "unwrap_or"
            && let [default] = args
            && result_parts(tcx, ty).is_some()
            && let Some(parsed) = self
                .parse_number(receiver)?
                .or(self.parse_radix(receiver)?)
                .or(self.utf8_text(receiver)?)
        {
            return Ok(format!("({parsed}).unwrap_or({})", self.expr(default)?));
        }
        if result_parts(tcx, ty).is_some() && matches!(name, "ok" | "is_err" | "is_ok") {
            return Ok(format!("{}.{name}()", self.capture_result(receiver)?));
        }
        // err() moves the error out as an Option. The fail channel carries
        // the BaError wrapper, so the payload is unwrapped back to the
        // error value Rust observes. The scrutinee evaluates the receiver
        // exactly once, preserving effect order.
        if name == "err" && args.is_empty() && result_parts(tcx, ty).is_some() {
            let captured = self.capture_result(receiver)?;
            let option = self.ty(self.check.expr_ty(e))?;
            // Captures are normalized at production: the payload is the
            // raw error value in both worlds.
            let payload = "baErr";
            return Ok(format!(
                "(match {captured} {{ .Ok(_) => {option}.None, .Err(baErr) => {option}.Some({payload}) }})"
            ));
        }
        let is = |sym| adt.is_some_and(|id| tcx.is_diagnostic_item(sym, id));
        let primitive_cell = matches!(ty.kind(), ty::Adt(def, cell_args)
            if tcx.is_diagnostic_item(sym::Cell, def.did()) && cell_args.type_at(0).is_primitive());
        if primitive_cell {
            match (name, args) {
                ("get", []) => return self.expr(receiver),
                ("set", [value]) => {
                    if let Some(param) = self.origin(receiver) {
                        self.effects.mutable.insert(param);
                    }
                    return Ok(format!("{} = {}", self.expr(receiver)?, self.expr(value)?));
                }
                _ => (),
            }
        }
        let result_adt = result_parts(tcx, ty).is_some();
        if result_adt
            && matches!(
                name,
                "and_then" | "map" | "map_or" | "or_else" | "unwrap_or" | "unwrap_or_else"
            )
            && !args.is_empty()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            return self.result_method(e, receiver, name, args);
        }
        let option = adt.is_some_and(|id| tcx.is_lang_item(id, LangItem::Option));
        // Blood infers [] as a zero-length array at an unwrap_or call.
        // Use the typed slice default and its existing escape checks.
        if name == "unwrap_or"
            && self.is_option_method(id)
            && crate::types::shared_slice(self.check.expr_ty(e))
            && let [fallback] = args
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, array) = fallback.kind
            && matches!(array.kind, E::Array([]))
        {
            return self.option_default(e, receiver, self.check.expr_ty(e));
        }
        // Stripping a prefix or suffix returns owned text in Blood, so unwrap_or also
        // needs an owned fallback even when Rust reuses the original &str.
        if name == "unwrap_or"
            && self.is_option_method(id)
            && let [fallback] = args
            && self.is_text_call(receiver, &["strip_prefix", "strip_suffix"])
        {
            let stripped = self.expr(receiver)?;
            let mut default = self.expr(fallback)?;
            if !matches!(fallback.kind, E::Lit(_)) {
                default = format!("({default})[0..].clone()");
            }
            return Ok(format!("{stripped}.unwrap_or({default})"));
        }
        if name == "unwrap_or"
            && self.is_option_method(id)
            && let [fallback] = args
            && (crate::types::shared_str(self.check.expr_ty(e))
                || matches!(self.check.expr_ty(e).kind(), ty::Ref(_, inner, hir::Mutability::Not)
                    if self.program.types.shared_handle_target(self.check.expr_ty(fallback).peel_refs()) == Some(*inner)
                        && self.program.types.shared_handle_data(self.check.expr_ty(fallback).peel_refs())))
        {
            // Rust copies the shared borrow. Blood consumes the option
            // and the eagerly evaluated default, both stored as snapshots.
            let source = self.expr(receiver)?;
            let default = self.expr(fallback)?;
            return Ok(format!("({source}).clone().unwrap_or(({default}).clone())"));
        }
        if option
            && matches!(
                name,
                "map"
                    | "and_then"
                    | "is_some_and"
                    | "is_none_or"
                    | "or"
                    | "or_else"
                    | "unwrap_or_else"
                    | "filter"
            )
            && let [arg] = args
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            return self.option_method(e, receiver, name, arg, None);
        }
        // Option::ok_or/ok_or_else produce a std.Result value. The error
        // argument of ok_or is evaluated eagerly after the receiver, exactly
        // like Rust; ok_or_else runs the closure only in the None arm.
        if option
            && matches!(name, "ok_or" | "ok_or_else")
            && let [arg] = args
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            let output = self.check.expr_ty(e);
            let movable = |t: Ty<'tcx>| {
                self.program.types.cloneable_data(t)
                    || (!self.program.types.borrowed(t) && self.ty(t).is_ok())
            };
            let droppable = |t: Ty<'tcx>| {
                self.program.types.cloneable_data(t) || t.is_primitive() || t.is_str()
            };
            let inner = match ty.kind() {
                ty::Adt(_, option_args) => option_args.type_at(0),
                _ => return Err("ok_or receiver".into()),
            };
            let Some((ok_out, err_out)) = result_parts(tcx, output) else {
                return Err("ok_or output".into());
            };
            // The Ok payload is moved into the result (or absent on None), so
            // it does not need a cloneable snapshot. A lazy error is likewise
            // constructed only when it is returned. An eager ok_or error is
            // evaluated even in the Some arm, where dropping it must stay
            // unobservable; keep that case restricted to inert data.
            let lazy_independent = name == "ok_or_else"
                && match self.check.expr_ty(arg).kind() {
                    ty::FnDef(..) => true,
                    ty::Closure(closure, _) if closure.is_local() => tcx
                        .closure_captures(closure.expect_local())
                        .iter()
                        .all(|capture| {
                            capture.is_by_ref()
                                || self.program.types.cloneable_data(capture.place.ty())
                        }),
                    _ => false,
                };
            let error_ok = if lazy_independent {
                movable(err_out)
            } else {
                droppable(err_out) || self.drop_inert_expr(arg, 0)
            };
            if !movable(inner)
                || !movable(ok_out)
                || (!error_ok && !self.option_io_error(err_out, arg, name == "ok_or_else"))
            {
                return Err("non-cloneable or borrowed ok_or".into());
            }
            let n = e.hir_id.local_id.as_u32();
            let subject = self.unique_local(format!("baOptionSubj{n}"));
            let payload = self.unique_local(format!("baPayload{n}"));
            let mut lines = vec![format!(
                "let {subject}: {} = {}",
                self.ty(ty)?,
                self.expr(receiver)?
            )];
            let none = if name == "ok_or" {
                let held = self.unique_local(format!("baErrHeld{n}"));
                lines.push(format!(
                    "let {held}: {} = {}",
                    self.ty(err_out)?,
                    self.expr(arg)?
                ));
                format!(".Err({held})")
            } else {
                let body = self.closure(arg, &[], &mut lines)?;
                format!(".Err({body})")
            };
            let result = self.unique_local(format!("baResultOut{n}"));
            let output_ty = self.ty(output)?;
            lines.push(format!(
                "let {result}: {output_ty} = match {subject} {{ .Some({payload}) => .Ok({payload}), .None => {none} }}"
            ));
            lines.push(result);
            self.std_results.insert(e.hir_id);
            return Ok(block(&lines));
        }
        let core = tcx.crate_name(id.krate).as_str() == "core" && tcx.trait_of_assoc(id).is_none();
        if option
            && core
            && matches!(name, "as_deref" | "unwrap_or_default" | "flatten")
            && args.is_empty()
        {
            return self.option_projection(e, receiver, name);
        }
        if option
            && core
            && matches!(name, "and" | "zip")
            && let [other] = args
        {
            return self.option_pair(e, receiver, other, name);
        }
        if option && core && name == "as_ref" && args.is_empty() {
            let ty::Adt(_, option_args) = ty.kind() else {
                return Err("Option::as_ref receiver".into());
            };
            let payload = option_args.type_at(0);
            let output_payload = match self.check.expr_ty(e).kind() {
                ty::Adt(def, out_args) if tcx.is_lang_item(def.did(), LangItem::Option) => {
                    match out_args.type_at(0).kind() {
                        ty::Ref(_, inner, hir::Mutability::Not) => *inner,
                        _ => return Err("Option::as_ref output".into()),
                    }
                }
                _ => return Err("Option::as_ref output".into()),
            };
            if output_payload != payload {
                return Err("Option::as_ref output".into());
            }
            if !self.program.types.cloneable_data(payload) {
                return Err("Option::as_ref payload".into());
            }
            return self.expr(receiver);
        }
        if name == "len"
            && args.is_empty()
            && matches!(receiver.kind, E::Path(_))
            && self.stream_item(self.check.expr_ty(receiver)).is_some()
        {
            return Ok(format!("{}.len()", self.expr(receiver)?));
        }
        if option
            && core
            && name == "replace"
            && let [replacement] = args
            && tcx.trait_of_assoc(id).is_none()
            && {
                let mut place = receiver;
                while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                    place = inner;
                }
                let mut simple = matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
                while let E::Field(base, _) = place.kind {
                    place = base;
                    while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                        place = inner;
                    }
                    simple = matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
                }
                simple
            }
        {
            let serial = e.hir_id.local_id.as_u32();
            let value = self.unique_local(format!("baReplacement{serial}"));
            let old = self.unique_local(format!("baReplaced{serial}"));
            let payload = self.unique_local(format!("baReplacePayload{serial}"));
            let replacement = self.value(replacement)?;
            let place = self.expr(receiver)?;
            let option_ty = self.ty(ty)?;
            return Ok(block(&[
                format!("let {value} = {replacement}"),
                format!(
                    "let {old}: {option_ty} = match move {place} {{ .Some({payload}) => {option_ty}.Some({payload}), .None => {option_ty}.None }}"
                ),
                format!("{place} = {option_ty}.Some({value})"),
                old,
            ]));
        }
        if option
            && core
            && name == "take"
            && args.is_empty()
            && matches!(receiver.kind, E::Index(..))
            && self.check.expr_ty(receiver) == ty
            && !self.program.types.borrowed(ty)
            && self.program.types.cloneable_data(ty)
        {
            // Resolve the checked index once, then move directly out of
            // the slot. Matching a temporary would clear only the copy.
            let mut lines = Vec::new();
            let place = self.vector_edit_place(receiver, &mut lines)?;
            self.require_storable(ty)?;
            lines.push(format!(
                "std.mem.replace(mut {place}, {}.None)",
                self.ty(ty)?
            ));
            return Ok(block(&lines));
        }
        if option && core && name == "take" && args.is_empty() && {
            let mut place = receiver;
            while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                place = inner;
            }
            let mut simple = matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
            while let E::Field(base, _) = place.kind {
                place = base;
                while let E::DropTemps(inner) | E::Use(inner, _) = place.kind {
                    place = inner;
                }
                simple = matches!(place.kind, E::Path(_) | E::Unary(UnOp::Deref, _));
            }
            simple
        } {
            // A take on rows empties the packed vector exactly as the option
            // take empties its place. The value is materialized through the
            // open helper so consumers keep the ordinary option shape.
            if self.rows_represented_place(receiver)
                && let Some((tree, item)) =
                    self.program.types.branch_rows(self.check.expr_ty(receiver))
                && self.inert_place(receiver)
            {
                let previous = std::mem::replace(&mut self.suppress_branch_open, true);
                let rows_place = self.expr(receiver);
                self.suppress_branch_open = previous;
                let rows_place = rows_place?;
                let item_text = self.ty(item)?;
                let rows = self.unique_local(format!("baTakeRows{}", e.hir_id.local_id.as_u32()));
                let open = &tree.open;
                return Ok(block(&[
                    format!("let {rows} = std.mem.replace(mut {rows_place}, [])"),
                    format!("{open}<{item_text}>(mut {rows})"),
                ]));
            }
            let place = self.expr(receiver)?;
            return self.take_option_place(e.hir_id.local_id.as_u32(), ty, &place);
        }
        if core
            && name == "then"
            && self.check.expr_ty(receiver).is_bool()
            && let [callback] = args
        {
            let output = self.check.expr_ty(e);
            // A String returned by the closure is already owned. Keep its
            // construction in the true arm, including any fallible indexing.
            let owned_string = matches!(output.kind(), ty::Adt(option, params)
                if tcx.is_lang_item(option.did(), LangItem::Option)
                    && params.type_at(0).ty_adt_def().is_some_and(|def|
                        tcx.is_lang_item(def.did(), LangItem::String)));
            if !owned_string && !self.plain_then_output(output) {
                return Err("then payload".into());
            }
            let test = self.unique_local(format!("baTest{}", e.hir_id.local_id.as_u32()));
            let ty = self.ty(output)?;
            let mut lines = vec![format!("let {test}: bool = {}", self.expr(receiver)?)];
            let value = self.closure(callback, &[], &mut lines)?;
            // Text inside Some is owned. Copy only inside the selected arm,
            // so a rejected condition never evaluates a slicing expression.
            let value = if self.program.types.borrowed(output) {
                format!("({value}).clone()")
            } else {
                value
            };
            lines.push(format!(
                "if {test} {{ {ty}.Some({value}) }} else {{ {ty}.None }}"
            ));
            return Ok(block(&lines));
        }
        if core
            && name == "then_some"
            && self.check.expr_ty(receiver).is_bool()
            && let [value] = args
        {
            let output = self.check.expr_ty(e);
            // Owned payloads can be moved into the prebuilt Option and dropped
            // with it on the false arm. Borrowed payloads still need the
            // snapshot/copy forms below so views cannot escape improperly.
            if !self.program.types.snapshot_output(output) && !self.owned_then_some_payload(output) {
                return Err("then_some payload".into());
            }
            // Rust evaluates the payload even when the condition is false.
            let n = e.hir_id.local_id.as_u32();
            let [test, some] = ["baTest", "baThen"].map(|x| self.unique_local(format!("{x}{n}")));
            let ty = self.ty(output)?;
            return Ok(block(&[
                format!("let {test}: bool = {}", self.expr(receiver)?),
                format!("let {some}: {ty} = {ty}.Some({})", self.value(value)?),
                format!("if {test} {{ {some} }} else {{ {ty}.None }}"),
            ]));
        }
        if option
            && matches!(name, "map_or" | "map_or_else")
            && let [default, callback] = args
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "core"
        {
            return self.option_method(e, receiver, name, callback, Some(default));
        }
        let literal_expect = name == "expect"
            && args.len() == 1
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                tcx.type_of(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .ty_adt_def()
                    .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::Option))
            })
            && matches!(args[0].kind, E::Lit(_));
        // These calls return a fresh Option. The slice lowering also checks
        // that views cannot escape. Moving a reusable borrowed tuple here
        // would invalidate subsequent reads.
        if option
            && (literal_expect || self.is_option_unwrap(id))
            && (self.is_text_call(receiver, &["split_once", "rsplit_once"])
                || self.check.type_dependent_def_id(receiver.hir_id).is_some_and(|method| {
                    self.inherent_slice_method(method, &["split_first", "split_last", "split_at_checked"])
                }))
        {
            let recv = self.expr(receiver)?;
            return Ok(format!(
                "(match move {recv} {{ .Some(baValue) => baValue, .None => {{ assert false }} }})"
            ));
        }
        if option && literal_expect {
            let recv = self.expr(receiver)?;
            return self.unwrap_option_call(e, receiver, &recv, false);
        }
        if option && self.is_option_unwrap(id) {
            if let Some(child) = self.open_child_argument(e)? {
                return Ok(child);
            }
            if let Some(field) = self.program.types.optional_projection(self.check.raw, e) {
                return Ok(Self::unwrap_read(&self.expr(field)?));
            }
            if let Some(place) = self.mutable_slice_place(e)? {
                return Ok(place);
            }
            if let Some(element) = self.checked_get(receiver)? {
                return Ok(element);
            }
            let recv = self.expr(receiver)?;
            return self.unwrap_option_call(e, receiver, &recv, self.snapshot_unwrap_receiver(e));
        }
        if tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && self.structural_heap(ty)
        {
            return self.heap_method(e, receiver, name, args);
        }
        // VecDeque and LinkedList are emulated on Blood's Vec, so they share
        // the vector paths. The emulated front operations cost O(n).
        let vec_deque = is(rustc_span::Symbol::intern("VecDeque"));
        let deque = vec_deque || is(rustc_span::Symbol::intern("LinkedList"));
        let vector = is(sym::Vec) || deque;
        if name == "push"
            && is(sym::Vec)
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && let [item] = args
        {
            if let Some(source) = self.branch_push_source(e) {
                let mut setup = Vec::new();
                let place = self.exclusive_place(receiver, &mut setup)?.ok_or("branch stack place")?;
                let value = self.expr(source)?;
                setup.push(format!("{place}.push(({value}).get().clone())"));
                return Ok(block(&setup));
            }
            if let Some((map, key)) = self.tree_entry_map_place(receiver)? {
                return self.edit_tree_entry(receiver, map, key, args);
            }
            if let Some((slot, init)) = self.optional_initializer(receiver) {
                return self.optional_vec_push(slot, init, item);
            }
        }
        if name == "drain"
            && is(sym::Vec)
            && let [range] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && let ty::Adt(_, params) = ty.kind()
        {
            if !self.owned_vector_element(params.type_at(0)) {
                return Err("Vec::drain requires owned data".into());
            }
            return self.discard_vec_range(e, receiver, range);
        }
        if name == "retain"
            && is(sym::Vec)
            && let [callback] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && let ty::Adt(_, params) = ty.kind()
        {
            return self.vec_retain(e, receiver, callback, params.type_at(0));
        }
        if args.is_empty()
            && self.inherent_vec_method(id, &["dedup"])
            && is(sym::Vec)
            && let ty::Adt(_, params) = ty.kind()
            && self.program.types.global_allocator(params)
        {
            return self.vec_dedup(e, receiver, params.type_at(0));
        }
        // The emulation is a Blood Vec: back operations are the Vec ones.
        let name = if deque && tcx.trait_of_assoc(id).is_none() {
            match name {
                "push_back" => "push",
                "pop_back" => "pop",
                other => other,
            }
        } else {
            name
        };
        let string = adt.is_some_and(|id| tcx.is_lang_item(id, LangItem::String));
        if name == "into_bytes"
            && args.is_empty()
            && string
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && matches!(self.check.expr_ty(e).kind(), ty::Adt(def, params)
                if tcx.is_diagnostic_item(sym::Vec, def.did()) && params.type_at(0) == tcx.types.u8)
        {
            let input = self.expr(receiver)?;
            let bytes = self.unique_local(format!("baIntoBytes{}", e.hir_id.local_id.as_u32()));
            return Ok(format!(
                "{{ let {bytes}: [u8] = {input}; ({bytes}[..]).to_vec() }}"
            ));
        }
        // Both the slice methods and the VecDeque methods permute the
        // logical sequence. Borrow its storage only after evaluating shift.
        if matches!(name, "rotate_left" | "rotate_right")
            && let [shift] = args
            && (self.inherent_slice_method(id, &["rotate_left", "rotate_right"])
                || (vec_deque
                    && tcx.trait_of_assoc(id).is_none()
                    && tcx.crate_name(id.krate).as_str() == "alloc"))
        {
            let mut lines = Vec::new();
            let (elem, place) = match ty.kind() {
                ty::Adt(_, params) if vector => (
                    params.type_at(0),
                    self.vector_edit_place(receiver, &mut lines)?,
                ),
                ty::Slice(elem) | ty::Array(elem, _) => {
                    (*elem, self.rotation_place(receiver, &mut lines)?)
                }
                _ => return Err("rotate of a non-slice".into()),
            };
            let at = self.unique_local(format!("baShift{}", e.hir_id.local_id.as_u32()));
            lines.push(format!("let {at}: u64 = {}", self.expr(shift)?));
            self.helper("baRotate");
            lines.push(format!(
                "baRotate<{}>(mut {place}, {at}, {})",
                self.ty(elem)?,
                name == "rotate_right"
            ));
            return Ok(block(&lines));
        }
        if deque && tcx.trait_of_assoc(id).is_none() {
            // Other methods, such as `remove`, differ from their Vec namesakes.
            if !matches!(
                name,
                "push"
                    | "pop"
                    | "insert"
                    | "len"
                    | "is_empty"
                    | "clear"
                    | "truncate"
                    | "swap"
                    | "push_front"
                    | "pop_front"
                    | "front"
                    | "back"
            ) {
                return Err(format!("method {}", tcx.def_path_str(id)));
            }
            // push_back/pop_back are exactly Vec push/pop on the emulation.
            // push_front inserts at index zero, which is never out of bounds,
            // so the impossible error branch is unreachable like vector insert.
            // pop_front is exactly `(try v.remove(0)).ok()`: empty yields None.
            if name == "push_front"
                && let [item] = args
                && let ty::Adt(_, params) = ty.kind()
            {
                let element = params.type_at(0);
                // Vec insertion transfers the element and shifts the existing
                // owned values; no copy of the inserted element is needed.
                // Borrowed data still cannot be detached into owned storage.
                if self.program.types.borrowed(element) {
                    return Err("deque edit requires owned data".into());
                }
                let mut lines = Vec::new();
                let recv = self.vector_edit_place(receiver, &mut lines)?;
                let var = self.unique_local(format!("baArg{}", item.hir_id.local_id.as_u32()));
                let item_ty = self.ty(self.check.expr_ty_adjusted(item))?;
                let item_value = if self.plain_copy_data(element) {
                    self.expr(item)?
                } else {
                    self.value(item)?
                };
                lines.push(format!("let {var}: {item_ty} = {item_value}"));
                lines.push(format!(
                    "match (try {recv}.insert(0u64, {var})) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
                ));
                return Ok(block(&lines));
            }
            if name == "pop_front" && args.is_empty() {
                let mut lines = Vec::new();
                let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                    return Err("pop_front of a non-place".into());
                };
                let target = self.check.expr_ty(e);
                if self.program.types.borrowed(target)
                    && !self.program.types.snapshot_cloneable_data(target)
                {
                    return Err("pop_front of a borrowed element".into());
                }
                lines.push(format!("(try {place}.remove(0u64)).ok()"));
                if lines.len() == 1 {
                    return Ok(lines.pop().unwrap());
                }
                return Ok(block(&lines));
            }
            if matches!(name, "front" | "back") && args.is_empty() {
                // The Rust reference is read-only, so a snapshot copy is exact
                // for every use the borrow checker accepts.
                let ty::Adt(_, params) = ty.kind() else {
                    return Err("deque receiver".into());
                };
                let element = params.type_at(0);
                if !self.program.types.cloneable_data(element) {
                    return Err("deque element".into());
                }
                let mut base = receiver;
                while let E::Field(inner, _) = base.kind {
                    base = inner;
                }
                if !matches!(base.kind, E::Path(_)) {
                    return Err("computed deque receiver".into());
                }
                let recv = self.expr(receiver)?;
                let output = self.ty(self.check.expr_ty(e))?;
                let index = if name == "front" {
                    "0u64".to_string()
                } else {
                    format!("{recv}.len() - 1u64")
                };
                return Ok(format!(
                    "(if {recv}.len() == 0 {{ {output}.None }} else {{ {output}.Some({recv}[{index}].clone()) }})"
                ));
            }
        }
        if string && name == "pop" && args.is_empty() && self.inherent_string_method(id) {
            let mut lines = Vec::new();
            let recv = self.vector_edit_place(receiver, &mut lines)?;
            self.helper("baPopChar");
            lines.push(format!("baPopChar(mut {recv})"));
            return Ok(block(&lines));
        }
        if string
            && name == "truncate"
            && let [at] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            let mut lines = Vec::new();
            let recv = self.vector_edit_place(receiver, &mut lines)?;
            let len = self.unique_local(format!("baLen{}", at.hir_id.local_id.as_u32()));
            lines.push(format!("let {len}: u64 = {}", self.expr(at)?));
            lines.push(format!(
                "if {len} < {recv}.len() {{ assert {recv}.is_char_boundary({len})\n    {recv} = ({recv}[0..{len}]).clone() }}"
            ));
            return Ok(block(&lines));
        }
        if self.inherent_vec_method(id, &["try_reserve_exact"])
            && let [additional] = args
            && let ty::Adt(def, params) = self.check.expr_ty(receiver).kind()
            && tcx.is_diagnostic_item(sym::Vec, def.did())
            && self.program.types.global_allocator(params)
            && let Some(local) = self.fresh_vector_reservation(e, receiver)
        {
            let element = params.type_at(0);
            if !element.is_numeric() || wide_int(element) {
                return Err("fallible vector reservation requires a concrete scalar".into());
            }
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let layout = tcx.layout_of(env.as_query_input(element))
                .map_err(|_| "vector element layout")?;
            let size = layout.size.bytes();
            let align = layout.align.abi.bytes();
            let element = self.ty(element)?;
            let (_, error) = result_parts(tcx, self.check.expr_ty(e)).ok_or("reservation error")?;
            let error = self.ty(error)?;
            let place = self.local_name(local);
            let count = self.unique_local(format!("baAdditional{}", additional.hir_id.local_id.as_u32()));
            let amount = self.expr(additional)?;
            // The provider reserves storage in the actual vector, or returns
            // the original TryReserveError without changing it. Evaluate the
            // count before taking the mutable loan (it may read the vector).
            let service = format!("BaVecReserve_{element}");
            self.program.types.witness_declarations.borrow_mut().insert(
                service.clone(),
                format!("pub service {service} {{\n    fn exact(mut source: Vec<{element}>, size: u64, align: u64, additional: u64) -> std.Result<(), {error}>;\n}}"),
            );
            self.effects.needs.insert(service.clone());
            self.std_results.insert(e.hir_id);
            return Ok(block(&[
                format!("let {count}: u64 = {amount}"),
                format!("{service}.exact(mut {place}, {size}u64, {align}u64, {count})"),
            ]));
        }
        // Vector capacity is outside Blood's observable sequence model, so a
        // successful reserve lowers to no content mutation. Capacity overflow
        // is observable: alloc rejects a request above isize::MAX bytes before
        // attempting allocation. Keep the same evaluation order as the string
        // reserve lowering: receiver, saved length, then additional once.
        if is(sym::Vec)
            && matches!(name, "reserve" | "reserve_exact" | "shrink_to_fit")
            && adt.is_some_and(|def| def.krate == id.krate)
            && tcx.trait_of_assoc(id).is_none()
            && let ty::Adt(_, params) = ty.kind()
            && self.program.types.global_allocator(params)
        {
            let mut lines = Vec::new();
            let place = self.vector_edit_place(receiver, &mut lines)?;
            // Shrinking preserves length and all elements. Receiver effects
            // and index checks still run even when capacity is unobservable.
            if name == "shrink_to_fit" {
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let [additional] = args else {
                return Err("vector reserve argument".into());
            };
            let element = params.type_at(0);
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let Ok(layout) = tcx.layout_of(env.as_query_input(element)) else {
                return Err("vector element layout".into());
            };
            let usize_max = u64::MAX >> (64 - tcx.data_layout.pointer_size().bits());
            let size = layout.size.bytes();
            let max_len = if size == 0 { usize_max } else { (usize_max / 2) / size };
            let len = self.unique_local(format!(
                "baVecReserveLen{}",
                additional.hir_id.local_id.as_u32()
            ));
            let amount = self.unique_local(format!(
                "baVecReserve{}",
                additional.hir_id.local_id.as_u32()
            ));
            lines.push(format!("let {len}: u64 = {place}.len()"));
            lines.push(format!("let {amount}: u64 = {}", self.expr(additional)?));
            lines.push(format!("assert {amount} <= {max_len}u64 - {len}"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if string
            && matches!(name, "reserve" | "reserve_exact")
            && self.inherent_string_method(id)
            && let [additional] = args
        {
            // Text capacity is outside Blood's representation, just as for
            // String::with_capacity. Reserve has no effect on contents; keep
            // evaluation order and the capacity-overflow panic that does not
            // depend on the unknown current capacity.
            let mut lines = Vec::new();
            let recv = self.expr(receiver)?;
            let len = self.unique_local(format!("baReserveLen{}", receiver.hir_id.local_id.as_u32()));
            let amount = self.unique_local(format!("baReserve{}", additional.hir_id.local_id.as_u32()));
            lines.push(format!("let {len}: u64 = ({recv}).len()"));
            lines.push(format!("let {amount}: u64 = {}", self.expr(additional)?));
            let max = (1u64 << (tcx.data_layout.pointer_size().bits() - 1)) - 1;
            lines.push(format!("assert {amount} <= {max}u64 - {len}"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if string
            && matches!(
                name,
                "push" | "push_str" | "insert" | "insert_str" | "replace_range" | "remove"
            )
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            return self.edit_string(receiver, name, args);
        }
        if vector
            && matches!(name, "remove" | "insert")
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && let ty::Adt(_, params) = ty.kind()
        {
            if !self.owned_vector_element(params.type_at(0)) {
                return Err("vector edit requires owned data".into());
            }
            let mut lines = Vec::new();
            let recv = self.vector_edit_place(receiver, &mut lines)?;
            let mut values = Vec::new();
            for arg in args {
                let var = self.unique_local(format!("baArg{}", arg.hir_id.local_id.as_u32()));
                let ty = self.ty(self.check.expr_ty_adjusted(arg))?;
                lines.push(format!("let {var}: {ty} = {}", self.value(arg)?));
                values.push(var);
            }
            // Blood reports invalid indices through NotFound. Rust panics.
            let values = values.join(", ");
            let ok = if name == "remove" {
                ".Ok(v) => v"
            } else {
                ".Ok(_) => ()"
            };
            lines.push(format!(
                "match (try {recv}.{name}({values})) {{ {ok}, .Err(_) => {{ assert false }} }}"
            ));
            return Ok(block(&lines));
        }
        let to_owned = name == "to_owned"
            && args.is_empty()
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::borrow::ToOwned::to_owned" | "alloc::borrow::ToOwned::to_owned"
            );
        let slice_copy = name == "to_vec"
            && args.is_empty()
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && tcx.impl_of_assoc(id).is_some_and(|imp| {
                tcx.type_of(imp)
                    .instantiate_identity()
                    .skip_normalization()
                    .is_slice()
            });
        if slice_copy
            || (to_owned
                && (ty.is_slice() || vector)
                && self
                    .check
                    .expr_ty(e)
                    .ty_adt_def()
                    .is_some_and(|d| tcx.is_diagnostic_item(sym::Vec, d.did())))
        {
            let (element, method) = match ty.kind() {
                ty::Slice(elem) | ty::Array(elem, _) => (*elem, "to_vec"),
                ty::Adt(_, params) if vector => (params.type_at(0), "clone"),
                _ => return Err("custom to_vec receiver".into()),
            };
            if element.has_non_region_param() {
                if let ty::Param(_) = element.kind()
                    && (ty.is_slice() || is(sym::Vec))
                {
                    return self.clone_sequence_elements(receiver, element);
                }
                return Err("generic sequence element".into());
            } else if !element.is_numeric()
                && !element.is_bool()
                && !element.is_char()
                && !self.plain_copy_data(element)
            {
                return Err("to_vec element".into());
            }
            if self.handwritten_clone(element) {
                return Err("clone of a type with a handwritten Clone impl".into());
            }
            let source = match receiver.kind {
                E::Index(base, index, _) if self.range_full(index) => {
                    self.partial_slice(base, index)?
                }
                _ => self.expr(receiver)?,
            };
            return Ok(format!("({source}).{method}()"));
        }
        let shared = self.program.types.shared_text(ty);
        // A method found through a Cow's auto-deref runs on the text itself.
        let cow_text = crate::types::cow_str(tcx, ty)
            && tcx
                .impl_of_assoc(id)
                .is_some_and(|imp| tcx.type_of(imp).skip_binder().is_str());
        let text = ty.is_str() || string || shared || cow_text;
        if name == "clone"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Clone))
            && self.check.expr_ty(e) == ty
        {
            if string || shared {
                return Ok(format!("({}).clone()", self.expr(receiver)?));
            }
            if self.program.types.integer_range(ty) {
                let copy = self.unique_local(format!("baRange{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("let {copy}: {} = {}", self.ty(ty)?, self.expr(receiver)?),
                    format!("({copy}.0, {copy}.1)"),
                ]));
            }
        }
        if name == "clone"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::Clone))
            && self.plain_copy_data(ty)
        {
            return Ok(format!("({}).clone()", self.expr(receiver)?));
        }
        if name == "to_owned"
            && args.is_empty()
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_diagnostic_item(rustc_span::Symbol::intern("ToOwned"), tr))
        {
            if !self.plain_copy_data(ty) && !text {
                return Err("to_owned receiver".into());
            }
            let recv = self.expr(receiver)?;
            if ty.is_slice() {
                return Ok(format!("({recv}).to_vec()"));
            }
            if vector || ty.is_array() || text || ty.is_primitive() {
                return Ok(format!("({recv}).clone()"));
            }
            if self.plain_copy_data(ty) {
                return Ok(format!("({recv}).clone()"));
            }
            return Err("to_owned receiver".into());
        }
        if name == "is_empty" && self.program.types.integer_range(ty) && !id.is_local() {
            let range = self.unique_local(format!("baRange{}", e.hir_id.local_id.as_u32()));
            return Ok(block(&[
                format!("let {range}: {} = {}", self.ty(ty)?, self.expr(receiver)?),
                format!("{range}.0 >= {range}.1"),
            ]));
        }
        let inherent =
            text && tcx.crate_name(id.krate).as_str() == "core" && tcx.trait_of_assoc(id).is_none();
        if let Some(code) = self.text_or_path_call(e, id, receiver, args) {
            return code;
        }
        if let Some(value) = self.ascii_sequence(id, receiver, args)? {
            return Ok(value);
        }
        if inherent && let Some(value) = self.text_matches(name, receiver, args)? {
            return Ok(value);
        }
        if text && let Some(value) = self.replace_text(id, receiver, args)? {
            return Ok(value);
        }
        if text
            && args.is_empty()
            && matches!(name, "to_ascii_lowercase" | "to_ascii_uppercase")
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            self.helper("baAsciiCase");
            return Ok(format!(
                "baAsciiCase({}, {})",
                self.expr(receiver)?,
                name.ends_with("uppercase")
            ));
        }
        if string
            && name == "as_str"
            && args.is_empty()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            return self.expr(receiver);
        }
        // Vec::resize(new_len, value): truncate or extend with clones. The
        // blood pop/push loops are exact for Copy element data; generic or
        // handwritten-Clone elements stay out because clone provenance is not
        // provable. Both arguments evaluate once, before any mutation.
        if vector
            && name == "resize"
            && let [length, fill] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            let element = match self.check.expr_ty(receiver).peel_refs().kind() {
                ty::Adt(_, params) => params.type_at(0),
                _ => return Err("resize element".into()),
            };
            let param_copy = match element.kind() {
                ty::Param(param) => {
                    let name = if param.name == rustc_span::kw::SelfUpper {
                        "BaSelf".to_owned()
                    } else {
                        ident(param.name)
                    };
                    self.program.functions[&self.key]
                        .generics
                        .iter()
                        .any(|generic| generic.starts_with(&format!("{name}: Copy")))
                }
                _ => false,
            };
            if !param_copy
                && (matches!(element.kind(), ty::Param(_))
                    || !self.program.types.cloneable_data(element)
                    || self.handwritten_clone(element))
            {
                return Err("resize element".into());
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("resized place".into());
            };
            let n = e.hir_id.local_id.as_u32();
            let target = self.unique_local(format!("baRszLen{n}"));
            let value = self.unique_local(format!("baRszVal{n}"));
            let gone = self.unique_local(format!("baRszGone{n}"));
            lines.push(format!("let {target}: u64 = {}", self.expr(length)?));
            let elem_ty = self.ty(element)?;
            lines.push(format!("let {value}: {elem_ty} = {}", self.expr(fill)?));
            lines.push(format!(
                "while {place}.len() > {target} {{ let {gone}: bool = (try {place}.pop()).is_ok() }}"
            ));
            lines.push(format!(
                "while {place}.len() < {target} {{ {place}.push(({value}).clone()) }}"
            ));
            return Ok(block(&lines));
        }
        if vector
            && let [index] = args
            && let Some(code) = self.vec_index_edit(e, id, receiver, index)?
        {
            return Ok(code);
        }
        // Vec::pop is exactly `(try v.pop()).ok()`: both fail empty and
        // yield the last element otherwise, and the error carries no
        // observable payload. The receiver must be an exclusive place so
        // the mutation lands on the original vector.
        if vector
            && name == "pop"
            && args.is_empty()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("pop of a non-place".into());
            };
            let target = self.check.expr_ty(e);
            // A Vec<&str> stores owned copies of immutable text in Blood.
            // Popping transfers that copy into the Option.
            if let Some(node) = self.branch_pop(e) {
                self.require_tree_snapshot(node, true)?;
            } else if self.program.types.borrowed(target) && !self.shared_text_vec(ty) {
                return Err("pop of a borrowed element".into());
            }
            lines.push(format!("(try {place}.pop()).ok()"));
            if lines.len() == 1 {
                return Ok(lines.pop().unwrap());
            }
            return Ok(block(&lines));
        }
        // slice::sort/sort_unstable on primitive elements: equal elements
        // are indistinguishable, so stability is unobservable and any correct
        // sort is exact. `&str` elements compare by value in both languages;
        // String derives Ord over its byte buffer, the same lexicographic
        // byte order as str.
        if matches!(name, "sort" | "sort_unstable")
            && args.is_empty()
            && self.inherent_slice_method(id, &["sort", "sort_unstable"])
            && let Some(elem) = match self.check.expr_ty(receiver).peel_refs().kind() {
                ty::Slice(elem) => Some(*elem),
                ty::Array(elem, _) => Some(*elem),
                ty::Adt(def, params) if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                    Some(params.type_at(0))
                }
                _ => None,
            }
        {
            let sort = if let ty::Alias(_, alias) = elem.kind()
                && let ty::AliasTyKind::Projection { def_id } = alias.kind
                && tcx.is_diagnostic_item(sym::IteratorItem, def_id)
                && let Some(ord) = tcx.get_diagnostic_item(sym::Ord)
                && self.trait_bound_proven(ord, elem)
            {
                self.method_witnesses.push((sym::Ord, tcx.mk_args(&[elem.into()])));
                "sort()".to_string()
            } else if !wide_int(elem)
                && (self.blood_ordered(elem) || elem.peel_refs().is_str())
            {
                "sort()".to_string()
            } else {
                self.derived_record_sort(elem).ok_or("sort of a non-scalar element")?
            };
            let mut lines = Vec::new();
            // Generic items can be affine. Sort a bounded mutable view in
            // place so neither a clone nor a move from a shared view is needed.
            if matches!(elem.kind(), ty::Param(_))
                && let Some(view) = self.mutable_subslice_view(receiver, &mut lines)?
            {
                lines.push(format!("{view}.{sort}"));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            // Split aliases have no standalone Blood binding. Reuse the
            // checked parent window only when writeback is a scalar copy.
            let dest = if self.scalar_sequence_element(self.check.expr_ty(receiver)).is_some() {
                self.subslice_or_alias(receiver, &mut lines)?
            } else if self.mutable_range_alias(receiver).is_some() {
                return Err("sort of a non-scalar split window".into());
            } else {
                self.subslice_dest(receiver, &mut lines)?
            };
            if let Some((base, start, end)) = dest {
                // A Blood slice view is shared, so the ordered copy is
                // written back element by element. Scalars copy bitwise, and
                // the bounds have already been asserted above.
                let suffix = e.hir_id.local_id.as_u32();
                let tmp = self.unique_local(format!("baSortTmp{suffix}"));
                let at = self.unique_local(format!("baSortAt{suffix}"));
                lines.push(format!(
                    "let {tmp}: Vec<{}> = {base}[{start}..{end}].to_vec()",
                    self.ty(elem)?
                ));
                lines.push(format!("{tmp}.{sort}"));
                lines.push(format!("let {at}: u64 = 0"));
                lines.push(format!(
                    "while {at} < {tmp}.len() {{ {base}[{start} + {at}] = {tmp}[{at}].clone(); {at} = {at} + 1 }}"
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("sort of a non-place".into());
            };
            lines.push(format!("{place}.{sort}"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if name == "reverse" && args.is_empty() && self.inherent_slice_method(id, &["reverse"]) {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let mut lines = Vec::new();
            // Vec reverses in place without copying even non-Copy elements.
            if receiver_ty
                .ty_adt_def()
                .is_some_and(|d| tcx.is_diagnostic_item(sym::Vec, d.did()))
            {
                let place = self.vector_edit_place(receiver, &mut lines)?;
                lines.push(format!("{place}.reverse()"));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            if !matches!(receiver_ty.kind(), ty::Slice(_) | ty::Array(..)) {
                return Err("reverse of a non-slice".into());
            }
            let suffix = e.hir_id.local_id.as_u32();
            let [width, at] = ["baRevWidth", "baRevAt"]
                .map(|name| self.unique_local(format!("{name}{suffix}")));
            if let Some((base, start, end)) = self.subslice_dest(receiver, &mut lines)? {
                // slice::reverse is pairwise in-place exchange. Unlike a
                // temporary copy, swapping needs no Clone/Copy capability and
                // preserves affine and generic elements exactly.
                lines.push(format!("let {width}: u64 = {end} - {start}"));
                lines.push(format!("let {at}: u64 = 0"));
                lines.push(format!(
                    "while {at} < {width} / 2u64 {{ {base}.swap({start} + {at}, ({start} + {width} - 1u64) - {at}); {at} += 1 }}"
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("reverse of a non-place".into());
            };
            lines.push(format!("let {width}: u64 = {place}.len()"));
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {width} / 2u64 {{ {place}.swap({at}, ({width} - 1u64) - {at}); {at} += 1 }}"
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if let [pattern] = args
            && self.inherent_slice_method(id, &["starts_with", "ends_with"])
        {
            return self.slice_affix(e, receiver, pattern, name == "ends_with");
        }
        if name == "contains"
            && let [value] = args
            && self.inherent_slice_method(id, &["contains"])
        {
            return self.slice_contains(e, receiver, value);
        }
        // str::find with a text pattern: Blood's find answers the same byte
        // index and reports a miss through NotFound, so the Option is the
        // failure channel converted, exactly like hash lookups.
        if name == "find"
            && let [pattern] = args
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
            && ty.is_str()
            && self.check.expr_ty(pattern).peel_refs().is_str()
        {
            let recv = self.expr(receiver)?;
            let pattern = self.expr(pattern)?;
            return Ok(format!("(try {recv}.find({pattern})).ok()"));
        }
        // str::to_uppercase/to_lowercase: full Unicode case mapping through
        // the generated tables (see case_tables.rs) — byte-identical to Rust
        // std over every valid scalar value, multi-character expansions and
        // the final-sigma context rule included. The receiver appears once,
        // so effects evaluate exactly as in Rust.
        if (name == "to_uppercase" || name == "to_lowercase")
            && args.is_empty()
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
            && (ty.is_str()
                || ty
                    .ty_adt_def()
                    .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String)))
        {
            let recv = self.expr(receiver)?;
            let helper = if name == "to_uppercase" {
                "baToUppercase"
            } else {
                "baToLowercase"
            };
            return Ok(format!("{helper}({recv})"));
        }
        // str::is_char_boundary: same definition in both languages — the
        // byte index is zero or the length, or starts a UTF-8 sequence.
        if name == "is_char_boundary"
            && let [index] = args
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
            && ty.is_str()
        {
            let recv = self.expr(receiver)?;
            let index = self.expr(index)?;
            return Ok(format!("{recv}.is_char_boundary({index})"));
        }
        // str::split_at: byte-index split with the same panic as Rust —
        // Blood slicing rejects both out-of-range and non-boundary cuts.
        if name == "split_at"
            && let [mid] = args
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
            && (ty.is_str()
                || ty
                    .ty_adt_def()
                    .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String)))
        {
            let suffix = e.hir_id.local_id.as_u32();
            let text = self.unique_local(format!("baSplitText{suffix}"));
            let at = self.unique_local(format!("baSplitAt{suffix}"));
            // Blood cannot store str views in a tuple, so copy each half.
            return Ok(block(&[
                format!("let {text}: str = ({}).clone()", self.expr(receiver)?),
                format!("let {at}: u64 = {}", self.expr(mid)?),
                format!("({text}[0..{at}].clone(), {text}[{at}..].clone())"),
            ]));
        }
        // Copy backwards when the destination starts to the right. Even
        // for overlapping spans, each read precedes the write to that slot.
        if name == "copy_within"
            && let [range, dest] = args
            && self.inherent_slice_method(id, &["copy_within"])
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let elem = match receiver_ty.kind() {
                ty::Slice(elem) | ty::Array(elem, _) => Some(*elem),
                ty::Adt(def, params) if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                    Some(params.type_at(0))
                }
                _ => None,
            };
            let Some(elem) = elem else {
                return Err("copy_within receiver".into());
            };
            if !self.closed_copy(elem) {
                return Err("copy_within element".into());
            }
            let range_ty = self.check.expr_ty(range).peel_refs();
            if !self.program.types.integer_range(range_ty)
                || !matches!(range_ty.kind(), ty::Adt(_, range_args) if range_args.type_at(0) == tcx.types.usize)
                || self.check.expr_ty(dest).peel_refs() != tcx.types.usize
            {
                return Err("copy_within range".into());
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("copy_within of a non-place".into());
            };
            let suffix = e.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baCopyWithinRange{suffix}"));
            let target = self.unique_local(format!("baCopyWithinDest{suffix}"));
            let len = self.unique_local(format!("baCopyWithinLen{suffix}"));
            let count = self.unique_local(format!("baCopyWithinCount{suffix}"));
            let at = self.unique_local(format!("baCopyWithinAt{suffix}"));
            lines.push(format!("let {source}: (u64, u64) = {}", self.expr(range)?));
            lines.push(format!("let {target}: u64 = {}", self.expr(dest)?));
            lines.push(format!("let {len}: u64 = {place}.len()"));
            lines.push(format!("assert {source}.0 <= {source}.1"));
            lines.push(format!("assert {source}.1 <= {len}"));
            lines.push(format!("let {count}: u64 = {source}.1 - {source}.0"));
            lines.push(format!("assert {target} <= {len} - {count}"));
            // Copy through a single mutable view. Indexing the Vec field
            // twice keeps a shared view of the owner live across the write.
            let place = if matches!(receiver_ty.kind(), ty::Adt(..))
                && matches!(receiver.kind, E::Field(..))
                && elem.has_non_region_param()
            {
                self.helper("baVecLoan");
                let data = self.unique_local(format!("baCopyWithinData{suffix}"));
                lines.push(format!("let {data} = baVecLoan(mut {place})"));
                data
            } else {
                place
            };
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "if {target} <= {source}.0 {{
    while {at} < {count} {{
        {place}[{target} + {at}] = {place}[{source}.0 + {at}]
        {at} = {at} + 1
    }}
}} else {{
    {at} = {count}
    while {at} > 0 {{
        {at} = {at} - 1
        {place}[{target} + {at}] = {place}[{source}.0 + {at}]
    }}
}}"
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if matches!(name, "copy_from_slice" | "fill")
            && let [argument] = args
            && self.inherent_slice_method(id, &[name])
            && let Some(code) = self.write_chunk_range(receiver, argument, name == "fill")?
        {
            return Ok(code);
        }
        // Check the destination before evaluating the source, then check
        // lengths before the first copy or Clone::clone_from call.
        if matches!(name, "copy_from_slice" | "clone_from_slice")
            && let [source] = args
            && self.inherent_slice_method(id, &[name])
        {
            let mut lines = Vec::new();
            // A subslice destination evaluates its bounds and panics before
            // the source argument, so the destination is resolved first.
            let subslice = self.subslice_or_alias(receiver, &mut lines)?;
            let place = if subslice.is_none() {
                match self.exclusive_place(receiver, &mut lines)? {
                    Some(place) => Some(place),
                    None => return Err("copy_from_slice of a non-place".into()),
                }
            } else {
                None
            };
            let suffix = e.hir_id.local_id.as_u32();
            let src = self.unique_local(format!("baCopySrc{suffix}"));
            let at = self.unique_local(format!("baCopyAt{suffix}"));
            let source_ty = self.check.expr_ty(source).peel_refs();
            let elem = match source_ty.kind() {
                ty::Slice(elem) => *elem,
                ty::Array(elem, _) => *elem,
                _ => return Err("copy_from_slice source".into()),
            };
            if name == "clone_from_slice"
                && matches!(elem.kind(), ty::Param(_))
                && tcx.type_is_copy_modulo_regions(ty::TypingEnv::post_analysis(tcx, self.id), elem)
                && matches!(source_ty.kind(), ty::Slice(_))
                && (self.fixed_local(source)
                    || matches!(source.kind, E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Not, view)
                        if matches!(view.kind, E::Index(base, _, _)
                            if self.fixed_local(base) && self.check.expr_ty(base).peel_refs() == source_ty)))
            {
                let (length, slot) = match (&subslice, &place) {
                    (Some((base, start, end)), _) => {
                        (format!("({end} - {start})"), format!("{base}[{start} + {at}]"))
                    }
                    (_, Some(base)) if self.fixed_local(receiver) => {
                        (format!("{base}.len()"), format!("{base}[{at}]"))
                    }
                    _ => return Err("clone_from_slice destination".into()),
                };
                let witness = self.clone_from_witness(elem).ok_or("slice Clone witness")?;
                lines.push(format!("let {src} = {}", self.expr(source)?));
                lines.push(format!("assert {src}.len() == {length}"));
                lines.push(format!(
                    "for {at} in 0u64..{src}.len() {{ {witness}.clone_from(mut {slot}, {src}[{at}]) }}"
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let mut source_expr = source;
            while let E::Use(inner, _) | E::DropTemps(inner) | E::AddrOf(_, _, inner) =
                source_expr.kind
            {
                source_expr = inner;
            }
            if let E::Index(base, index, _) = source_expr.kind
                && self.range_full(index)
            {
                source_expr = base;
            }
            let (len, access) = self.slice_copy_source(source_expr, &src, &at, &mut lines)?;
            let value = if name == "copy_from_slice" {
                self.slice_copy_value(source_ty, access)?
            } else if self.scalar_sequence_element(source_ty).is_some() {
                format!("{access}.clone()")
            } else {
                return Err("copy_from_slice element".into());
            };
            if let Some((base, start, end)) = &subslice {
                lines.push(format!("assert {len} == ({end} - {start})"));
                lines.push(format!("let {at}: u64 = 0"));
                lines.push(format!(
                    "while {at} < {len} {{ {base}[{start} + {at}] = {value}; {at} = {at} + 1 }}"
                ));
                lines.push("()".into());
                return Ok(block(&lines));
            }
            let Some(place) = place else {
                return Err("copy_from_slice of a non-place".into());
            };
            lines.push(format!("assert {len} == {place}.len()"));
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {len} {{ {place}[{at}] = {value}; {at} = {at} + 1 }}"
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        // extend_from_slice appends a clone of each source element in
        // order. Scalar clones are bitwise; the receiver place is resolved
        // before the source argument, matching Rust's evaluation order.
        // Borrow checking already forbids the source aliasing the vector.
        if name == "extend_from_slice"
            && let [source] = args
            && !id.is_local()
            && tcx.trait_of_assoc(id).is_none()
            && tcx.crate_name(id.krate).as_str() == "alloc"
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let elem = match receiver_ty.kind() {
                ty::Adt(def, params) if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                    params.type_at(0)
                }
                _ => return Err("extend_from_slice receiver".into()),
            };
            if (!elem.is_numeric() && !elem.is_bool() && !elem.is_char()) || wide_int(elem) {
                if !matches!(elem.kind(), ty::Alias(_, alias)
                    if matches!(alias.kind, ty::AliasTyKind::Projection { .. }))
                {
                    return Err("extend_from_slice element".into());
                }
                return self.extend_projected_slice(receiver, source, elem);
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("extend_from_slice of a non-place".into());
            };
            let mut source_expr = source;
            while let E::Use(inner, _) | E::DropTemps(inner) | E::AddrOf(_, _, inner) =
                source_expr.kind
            {
                source_expr = inner;
            }
            if let E::Index(base, index, _) = source_expr.kind
                && self.range_full(index)
            {
                source_expr = base;
            }
            let suffix = e.hir_id.local_id.as_u32();
            let src = self.unique_local(format!("baExtendSrc{suffix}"));
            let at = self.unique_local(format!("baExtendAt{suffix}"));
            // str::as_bytes needs a slice context in Blood. Keep the type
            // before coercion so owned vectors and arrays retain their storage.
            let source_ty = self.check.expr_ty(source_expr).peel_refs();
            // A slice method borrows an owner that Rust keeps alive
            // until the end of the extend statement. Materialize that owner in
            // the same block, then reuse the materialized place while lowering
            // the method. This preserves both evaluation order and the exact
            // temporary lifetime without copying the input twice.
            let slice_owner = match source_expr.kind {
                E::MethodCall(_, owner, [], _)
                    if matches!(source_ty.kind(), ty::Slice(_))
                        && !owner.is_syntactic_place_expr()
                        && self
                            .check
                            .type_dependent_def_id(source_expr.hir_id)
                            .and_then(|method| tcx.trait_of_assoc(method))
                            .is_some_and(|tr| {
                                let owner_ty = self.check.expr_ty(owner);
                                tcx.is_diagnostic_item(sym::AsRef, tr)
                                    || (!tr.is_local()
                                        && self.program.types.is_copy(owner_ty)
                                        && super::transparent::transparent_array(tcx, owner_ty)
                                            .is_some_and(|layout| layout.element == elem))
                            }) =>
                {
                    Some(owner)
                }
                _ => None,
            };
            let value = if let Some(owner) = slice_owner {
                let owner_ty = self.check.expr_ty(owner);
                let temporary = self.unique_local(format!(
                    "baExtendOwner{}",
                    owner.hir_id.local_id.as_u32()
                ));
                let rendered = self.ty(owner_ty)?;
                let owner_value = self.expr(owner)?;
                lines.push(format!("let {temporary}: {rendered} = {owner_value}"));
                self.temporary_loan_roots.insert(owner.hir_id, temporary);
                let value = self.expr(source_expr);
                self.temporary_loan_roots.remove(&owner.hir_id);
                value?
            } else {
                self.expr(source_expr)?
            };
            if matches!(source_ty.kind(), ty::Slice(_)) {
                lines.push(format!("let {src}: {} = {value}", self.ty(source_ty)?));
            } else {
                lines.push(format!("let {src} = {value}"));
            }
            lines.push(format!("let {at}: u64 = 0"));
            lines.push(format!(
                "while {at} < {src}.len() {{ {place}.push({src}[{at}].clone()); {at} = {at} + 1 }}"
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        // slice::fill with a scalar: Clone of a scalar copies bitwise, and
        // the value is evaluated once before any write, as in Rust.
        if name == "fill"
            && let [value] = args
            && self.inherent_slice_method(id, &["fill"])
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            let elem = match receiver_ty.kind() {
                ty::Slice(elem) | ty::Array(elem, _) => *elem,
                ty::Adt(def, params) if tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                    params.type_at(0)
                }
                _ => return Err("fill receiver".into()),
            };
            let scalar = elem.is_numeric() && !wide_int(elem) || elem.is_bool() || elem.is_char();
            if !scalar && !(self.trivial_clone(elem) && self.closed_copy(elem)) {
                if elem.has_non_region_param() && matches!(receiver.kind, E::MethodCall(..)) {
                    return self.fill_projected_slice(receiver, elem, value);
                }
                return Err("fill of a non-scalar element".into());
            }
            let mut lines = Vec::new();
            let subslice = self.subslice_dest(receiver, &mut lines)?;
            let place = if subslice.is_none() {
                match self.exclusive_place(receiver, &mut lines)? {
                    Some(place) => Some(place),
                    None if scalar && lines.is_empty() && matches!(receiver.kind, E::MethodCall(..)) => {
                        return self.fill_projected_slice(receiver, elem, value);
                    }
                    None => return Err("fill of a non-place".into()),
                }
            } else {
                None
            };
            let suffix = e.hir_id.local_id.as_u32();
            let held = self.unique_local(format!("baFillValue{suffix}"));
            let at = self.unique_local(format!("baFillAt{suffix}"));
            lines.push(format!(
                "let {held}: {} = {}",
                self.ty(elem)?,
                self.expr(value)?
            ));
            lines.push(format!("let {at}: u64 = 0"));
            if let Some((base, start, end)) = &subslice {
                lines.push(format!(
                    "while {start} + {at} < {end} {{ {base}[{start} + {at}] = {held}.clone(); {at} = {at} + 1 }}"
                ));
            } else {
                let place = place.unwrap();
                lines.push(format!(
                    "while {at} < {place}.len() {{ {place}[{at}] = {held}.clone(); {at} = {at} + 1 }}"
                ));
            }
            lines.push("()".into());
            return Ok(block(&lines));
        }
        // slice::swap is native in Blood with the same bounds trap.
        if name == "swap"
            && let [first, second] = args
            && self.inherent_slice_method(id, &["swap"])
        {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            if !matches!(receiver_ty.kind(), ty::Slice(_) | ty::Array(..))
                && !receiver_ty
                    .ty_adt_def()
                    .is_some_and(|d| tcx.is_diagnostic_item(rustc_span::sym::Vec, d.did()))
            {
                return Err("swap receiver".into());
            }
            let mut lines = Vec::new();
            let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
                return Err("swap of a non-place".into());
            };
            lines.push(format!(
                "{place}.swap({}, {})",
                self.expr(first)?,
                self.expr(second)?
            ));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if name == "sort_by_key"
            && let [callback] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            return self.sort_by_key(e, receiver, callback);
        }
        if let [callback] = args
            && self.inherent_slice_method(id, &["sort_unstable_by"])
        {
            return self.sort_by(e, receiver, callback, true);
        }
        if name == "sort_by"
            && let [callback] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            return self.sort_by(e, receiver, callback, false);
        }
        if to_owned
            && text
            && self
                .check
                .expr_ty(e)
                .ty_adt_def()
                .is_some_and(|d| tcx.is_lang_item(d.did(), LangItem::String))
        {
            return Ok(format!("({}).clone()", self.expr(receiver)?));
        }
        if vector
            && name == "append"
            && let [source] = args
            && !id.is_local()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
            && let ty::Adt(_, params) = ty.kind()
        {
            if !self.owned_vector_element(params.type_at(0)) {
                return Err("append requires owned data".into());
            }
            let mut lines = Vec::new();
            let recv = self.vector_edit_place(receiver, &mut lines)?;
            let source = source.peel_borrows();
            let source_ty = self.check.expr_ty(source);
            if source_ty.peel_refs() != ty {
                return Err("append through a custom dereference".into());
            }
            let n = e.hir_id.local_id.as_u32();
            let values = match source.kind {
                E::Path(_) | E::Field(..) | E::Index(..) | E::Unary(UnOp::Deref, _) => {
                    self.vector_edit_place(source, &mut lines)?
                }
                _ if source_ty.is_ref() => return Err("append through a computed borrow".into()),
                _ => {
                    let tmp = self.unique_local(format!("baAppendValues{n}"));
                    let vector_ty = self.ty(ty)?;
                    lines.push(format!("let {tmp}: {vector_ty} = {}", self.expr(source)?));
                    tmp
                }
            };
            // Reverse then pop to move values in original order. The source
            // keeps its allocation and ends empty even when it is a field.
            lines.push(format!("{values}.reverse()"));
            lines.push(self.move_vec_tail(n, &values, &recv, "0"));
            lines.push("()".into());
            return Ok(block(&lines));
        }
        if name == "as_bytes" && args.is_empty() && text && tcx.trait_of_assoc(id).is_none() {
            return self.expr(receiver);
        }
        if name == "repeat"
            && let [count] = args
            && self.inherent_slice_method(id, &["repeat"])
            && let ty::Slice(element) = self.check.expr_ty(receiver).peel_refs().kind()
        {
            // alloc::slice::repeat copies Copy elements bitwise. The length
            // multiplication is checked before allocation; the source and
            // repetition count are each evaluated once, in argument order.
            if !element.is_primitive() || wide_int(*element) {
                return Err("slice repeat element".into());
            }
            let element_ty = self.ty(*element)?;
            let suffix = e.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baRepeatSource{suffix}"));
            let repetitions = self.unique_local(format!("baRepeatCount{suffix}"));
            let capacity = self.unique_local(format!("baRepeatCapacity{suffix}"));
            let owned = self.unique_local(format!("baRepeatOwned{suffix}"));
            let sequence = self.unique_local(format!("baRepeatSequence{suffix}"));
            let out = self.unique_local(format!("baRepeatOut{suffix}"));
            let round = self.unique_local(format!("baRepeatRound{suffix}"));
            let at = self.unique_local(format!("baRepeatAt{suffix}"));
            let bits = tcx.data_layout.pointer_size().bits();
            let max_usize = (1u128 << bits) - 1;
            let env = ty::TypingEnv::post_analysis(tcx, self.id);
            let size = tcx.layout_of(env.as_query_input(*element))
                .map_err(|_| "slice repeat layout")?.size.bytes();
            let max_items = (max_usize / 2) / u128::from(size.max(1));
            return Ok(block(&[
                format!("let {source} = {}", self.expr(receiver)?),
                format!(
                    "let {owned}: Vec<{element_ty}> = {{ let {sequence}: [{element_ty}] = {source}\n    {sequence}.to_vec() }}"
                ),
                format!("let {repetitions}: u64 = {}", self.expr(count)?),
                format!(
                    "assert {owned}.len() == 0 || {repetitions} <= {max_usize}u64 / {owned}.len()"
                ),
                format!("let {capacity}: u64 = {owned}.len() * {repetitions}"),
                format!("assert {capacity} <= {max_items}u64"),
                format!("let {out}: Vec<{element_ty}> = Vec.with_capacity<{element_ty}>({capacity})"),
                format!(
                    "if {capacity} > 0 {{ for {round} in 0..{repetitions} {} }}",
                    block(&[format!(
                        "for {at} in 0..{owned}.len() {}",
                        block(&[format!("{out}.push({owned}[{at}])")])
                    )])
                ),
                out,
            ]));
        }
        if text
            && name == "repeat"
            && let [count] = args
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none()
        {
            return Ok(format!(
                "std.text.repeat({}, {})",
                self.expr(receiver)?,
                self.expr(count)?
            ));
        }
        if name == "to_string"
            && args.is_empty()
            && tcx.is_diagnostic_item(rustc_span::Symbol::intern("to_string_method"), id)
        {
            // Display for char's case-mapping iterators writes every scalar
            // produced by the mapping. A char has no word context, so the
            // generated unconditional Unicode tables are the complete result.
            // Coherence prevents a user Display or ToString override for the
            // standard iterator type.
            if let E::MethodCall(_, case_receiver, [], _) = receiver.kind
                && let Some(case_id) = self.check.type_dependent_def_id(receiver.hir_id)
                && matches!(
                    tcx.item_name(case_id).as_str(),
                    "to_uppercase" | "to_lowercase"
                )
                && self.inherent_char_method(case_id)
                && self.check.expr_ty(case_receiver).peel_refs().is_char()
            {
                let upper = tcx.item_name(case_id).as_str() == "to_uppercase";
                let suffix = e.hir_id.local_id.as_u32();
                let input = self.unique_local(format!("baCaseInput{suffix}"));
                let scalars = self.unique_local(format!("baCaseScalars{suffix}"));
                let out = self.unique_local(format!("baCaseOut{suffix}"));
                return Ok(block(&[
                    format!("let {input}: u32 = {}", self.expr(case_receiver)?),
                    format!("let {scalars}: [u32; 3] = baCaseMapping({input}, {upper})"),
                    format!("let {out} = std.bytes.Bytes.new()"),
                    format!("baPushChar(mut {out}, {scalars}[0])"),
                    format!(
                        "if {scalars}[1] != 0u32 {{ baPushChar(mut {out}, {scalars}[1]) }}"
                    ),
                    format!(
                        "if {scalars}[2] != 0u32 {{ baPushChar(mut {out}, {scalars}[2]) }}"
                    ),
                    format!("{out}.to_str() ?? \"\""),
                ]));
            }
            let value = self.expr(receiver)?;
            if matches!(ty.kind(), ty::Float(..)) {
                let buf = self.unique_local(format!("baFloatText{}", e.hir_id.local_id.as_u32()));
                let mut lines = vec![format!("let {buf}: str = \"\"")];
                self.fmt_push_typed(
                    &buf, ty, value, receiver, None, FmtCtor::Display, &[], &[], &mut lines,
                )?;
                lines.push(buf);
                return Ok(block(&lines));
            }
            if ty.is_bool() {
                return Ok(format!("if {value} {{ \"true\" }} else {{ \"false\" }}"));
            }
            if ty.is_char() {
                return Ok(format!("std.text.from_scalar({value})"));
            }
            if ty.is_integral() {
                return self.integer_text(ty, value, e.hir_id.local_id.as_u32());
            }
        }
        if text
            && name == "to_string"
            && args.is_empty()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && matches!(
                tcx.def_path_str(id).as_str(),
                "std::string::ToString::to_string" | "alloc::string::ToString::to_string"
            )
        {
            return Ok(format!("({}).clone()", self.expr(receiver)?));
        }
        if name == "eq"
            && let [other] = args
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::PartialEq))
        {
            let textual = |ty: Ty<'tcx>| {
                let peeled = ty.peel_refs();
                peeled.is_str()
                    || peeled
                        .ty_adt_def()
                        .is_some_and(|def| tcx.is_lang_item(def.did(), LangItem::String))
            };
            if textual(self.check.expr_ty(receiver)) && textual(self.check.expr_ty(other)) {
                // Every str/String PartialEq implementation selected here is
                // the standard byte equality. Copying immutable text preserves
                // the receiver-then-argument evaluation order without moving
                // either borrowed operand.
                let suffix = e.hir_id.local_id.as_u32();
                let left = self.unique_local(format!("baEqLeft{suffix}"));
                let right = self.unique_local(format!("baEqRight{suffix}"));
                return Ok(block(&[
                    format!("let {left}: str = ({}).clone()", self.expr(receiver)?),
                    format!("let {right}: str = ({}).clone()", self.expr(other)?),
                    format!("{left} == {right}"),
                ]));
            }
        }
        if self.program.types.tree_map(ty)
            && name == "eq"
            && args.len() == 1
            && tcx
                .trait_of_assoc(id)
                .is_some_and(|tr| tcx.is_lang_item(tr, LangItem::PartialEq))
        {
            return self.tree_map_equality(e, receiver, ty, args);
        }
        // Vec may invoke both clone and clone_from on its elements. Limit the
        // structural copy to primitive elements with the global allocator.
        if let [source] = args
            && tcx.trait_of_assoc(id) == tcx.lang_items().clone_trait()
            && self.clone_from_method() == Some(id)
            && (self.program.types.tree_map(ty)
                || matches!(ty.kind(), ty::Adt(def, params)
                    if tcx.is_diagnostic_item(sym::Vec, def.did())
                        && self.program.types.global_allocator(params)
                        && params.type_at(0).is_primitive()
                        && self.check.expr_ty(receiver).peel_refs() == ty
                        && self.check.expr_ty(source).peel_refs() == ty
                        && Self::builtin_read(&self.check, receiver)
                        && Self::builtin_read(&self.check, source)))
        {
            if !self.local_field_place(receiver)
                || ty.has_param()
                || !self.program.types.snapshot_cloneable_data(ty)
                || self.program.types.handwritten_clone_data(ty)
            {
                return Err("clone_from requires inert cloneable data".into());
            }
            let recv = self.expr(receiver)?;
            let source = self.expr(source)?;
            return Ok(format!("{recv} = ({source}).clone()"));
        }
        if self.program.types.tree_map(ty) {
            let owner = tcx.trait_of_assoc(id);
            let inherent = owner.is_none() && tcx.impl_of_assoc(id).is_some_and(|imp| {
                let base = tcx.type_of(imp).skip_binder();
                base.ty_adt_def() == ty.ty_adt_def()
            });
            if inherent && matches!(
                name,
                "insert" | "remove" | "remove_entry" | "append" | "contains_key" | "get" | "get_key_value"
            ) || (name == "index" && owner.is_some() && owner == tcx.lang_items().index_trait())
            {
                return self.edit_map(receiver, ty, name, args);
            }
        }

        if self.program.types.tree_set(ty) {
            let inherent = tcx.trait_of_assoc(id).is_none() && tcx.impl_of_assoc(id).is_some_and(|imp| {
                let base = tcx.type_of(imp).skip_binder();
                base.ty_adt_def() == ty.ty_adt_def()
            });
            if inherent && name == "pop_first" && args.is_empty() {
                return self.pop_tree_set_first(receiver, ty);
            }
            if inherent && matches!(name, "insert" | "remove" | "contains") && args.len() == 1 {
                return self.edit_tree_set(receiver, ty, name, args);
            }
        }

        if self.program.types.sip_hasher(ty)
            && self.sip_hasher_method(id, name)
        {
            return self.sip_operation(receiver, name, args);
        }

        // `value.hash(&mut sip)`: the core Hash trait method invoked with the
        // SipHash support type as the hasher. Concrete receivers dispatch
        // statically to the primitive witness with the pinned core semantics.
        if name == "hash"
            && args.len() == 1
            && self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                self.tcx.crate_name(tr.krate).as_str() == "core"
                    && self.tcx.item_name(tr).as_str() == "Hash"
            })
            && self.program.types.sip_hasher(self.check.expr_ty_adjusted(&args[0]).peel_refs())
            && matches!(
                self.check.expr_ty_adjusted(receiver).peel_refs().kind(),
                ty::Uint(ty::UintTy::U8 | ty::UintTy::U32 | ty::UintTy::U64)
                    | ty::Int(ty::IntTy::I8 | ty::IntTy::I32 | ty::IntTy::I64)
                    | ty::Bool
            )
        {
            let receiver_ty = self.check.expr_ty_adjusted(receiver).peel_refs();
            let scalar = match receiver_ty.kind() {
                ty::Uint(ty::UintTy::U8) => "u8",
                ty::Int(ty::IntTy::I8) => "i8",
                ty::Uint(ty::UintTy::U32) => "u32",
                ty::Int(ty::IntTy::I32) => "i32",
                ty::Uint(ty::UintTy::U64) => "u64",
                ty::Int(ty::IntTy::I64) => "i64",
                ty::Bool => "bool",
                _ => unreachable!("scalar-only guard"),
            };
            // Rust evaluates the receiver before the argument expressions.
            // The witness call inlines both, so the receiver is materialized
            // ahead of the hasher-place setup: a receiver reading state that
            // the place evaluation writes must observe the earlier value.
            let item = self.expr(receiver)?;
            let serial = receiver.hir_id.local_id.as_u32();
            let item_local = self.unique_local(format!("baHashItem{serial}"));
            let mut setup = vec![format!("let {item_local} = {item}")];
            let Some(place) = self.exclusive_place(&args[0], &mut setup)? else {
                return Err("hash hasher place".into());
            };
            // Same-width signed and unsigned writes share the native byte
            // pattern through the bitwise widening conversion; emission is
            // driven by the typed set of dispatched concrete receivers.
            self.program
                .types
                .hash_scalar_impls
                .borrow_mut()
                .insert(scalar.to_string());
            self.helper("baSipWrite");
            setup.push(format!(
                "BaTrait_std_hash_Hash.hash_std__hash__DefaultHasher({item_local}, mut {place})"
            ));
            return Ok(block(&setup));
        }

        if (self.program.types.hash_map(ty) || self.program.types.hash_set(ty))
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "std" | "alloc" | "core")
        {
            return self.hash_operation(receiver, ty, name, args);
        }
        if matches!(name, "copied" | "cloned")
            && args.is_empty()
            && tcx.trait_of_assoc(id).is_none()
            && matches!(tcx.crate_name(id.krate).as_str(), "core" | "std" | "alloc")
        {
            // Blood never hands out references into its containers, so these
            // options already hold a copy of the pointee.
            let receiver_ty = self.check.expr_ty_adjusted(receiver);
            let inner_ref = match receiver_ty.kind() {
                ty::Adt(def, oargs) if tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                    match oargs.type_at(0).kind() {
                        ty::Ref(_, pointee, _) => Some(*pointee),
                        _ => None,
                    }
                }
                _ => None,
            };
            if let Some(pointee) = inner_ref {
                if !self.program.types.cloneable_data(pointee) {
                    return Err("copied/cloned of a non-cloneable pointee".into());
                }
                if name == "cloned" && self.handwritten_clone(pointee) {
                    return Err("clone of a type with a handwritten Clone impl".into());
                }
                return self.expr(receiver);
            }
        }
        let ordered = (self.program.types.tree_map(ty) || self.program.types.tree_set(ty))
            && args.is_empty()
            && tcx.crate_name(id.krate).as_str() == "alloc"
            && tcx.trait_of_assoc(id).is_none();
        let sequence = vector || text || ty.is_slice() || ty.is_array() || ordered;
        let supported = match name {
            "len" | "is_empty" => sequence,
            "push" => vector,
            "clear" => vector || ordered,
            "swap" => {
                ty.is_slice()
                    && args.len() == 2
                    && matches!(receiver.kind, E::Path(_))
                    && tcx.def_path_str(id) == "core::slice::<impl [T]>::swap"
            }
            "is_none" | "is_some" | "unwrap_or" => option,
            "abs" | "copysign" => ty.is_floating_point(),
            "is_nan" | "is_infinite" | "is_finite" | "floor" | "sqrt" | "to_bits" => {
                ty.is_floating_point()
            }
            _ => false,
        };
        if !supported {
            // A conversion through core's blanket `impl<T, U> Into<U> for T
            // where U: From<T>` is exactly `U::from(self)`: coherence
            // forbids a manual `Into` impl wherever `From` holds, so
            // successful `From` resolution proves the blanket body is the
            // only possible meaning. The reflexive impl is the identity.
            if name == "into"
                && args.is_empty()
                && tcx
                    .trait_of_assoc(id)
                    .is_some_and(|tr| tcx.is_diagnostic_item(sym::Into, tr))
            {
                let dest = self.check.expr_ty(e);
                let source_ty = self.check.expr_ty_adjusted(receiver);
                let exclusive = |ty: Ty<'tcx>| {
                    ty.walk().any(|arg| {
                        arg.as_type().is_some_and(|ty| {
                            matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut))
                        })
                    })
                };
                if exclusive(dest) || exclusive(source_ty) {
                    return Err("conversion of a mutable reference".into());
                }
                if dest == source_ty {
                    return self.expr(receiver);
                }
                if let Some(tr) = crate::program::integer_from_bound(tcx, self.id, source_ty, dest)
                    && let Some(from) = tcx.associated_items(tr)
                        .in_definition_order().find(|item| item.name().as_str() == "from")
                {
                    let site = tcx.mk_args(&[dest.into(), source_ty.into()]);
                    return self.call_operation_with_site(
                        e, tr, from.def_id, &[receiver], false, Some(site),
                    );
                }
                let convert = (|| {
                    let tr = tcx.get_diagnostic_item(sym::From)?;
                    let from = tcx
                        .associated_items(tr)
                        .in_definition_order()
                        .find(|item| item.name().as_str() == "from")?;
                    let env = ty::TypingEnv::post_analysis(tcx, self.id);
                    let args = tcx.mk_args(&[dest.into(), source_ty.into()]);
                    let instance =
                        ty::Instance::try_resolve(tcx, env, from.def_id, args).ok()??;
                    Some((instance.def_id(), instance.args))
                })();
                if let Some((ftarget, ftypes)) = convert
                    && ftarget.is_local()
                {
                    return self.invoke_instantiated(
                        self.call_key(ftarget, ftypes)?,
                        &[receiver],
                        None,
                        Some(ftypes),
                        None,
                        None,
                    );
                }
            }
            if !target.is_local() {
                if let Some(code) = self.external_mir_call(target, types, e, &all)? {
                    return Ok(code);
                }
                if let Some(code) = self.external_mir_mut_call(target, types, e, &all)? {
                    return Ok(code);
                }
                if let Some(code) = self.external_buffer_writer(target, &all)? {
                    return Ok(code);
                }
            }
            return Err(format!("method {}", tcx.def_path_str(id)));
        }
        let recv = self.expr(receiver)?;
        if vector
            && name == "push"
            && let [item] = args
        {
            // Push keeps the value. A Rust shared string/slice therefore needs
            // its snapshot copy, while an already owned value moves unchanged.
            let value = if matches!(self.check.expr_ty(item).kind(), ty::Param(_))
                && self.program.types.is_copy(self.check.expr_ty(item))
            {
                // A Copy generic read through a Blood view still needs an
                // owned element for the vector to keep.
                format!("({}).clone()", self.expr(item)?)
            } else if matches!(item.kind, E::Match(..))
                && let ty = self.check.expr_ty(item)
                && matches!(ty.kind(), ty::Adt(..))
                && !ty.has_non_region_param()
                && !self.program.types.borrowed(ty)
                && !self.program.types.is_copy(ty)
            {
                // A by-value match produces an owned temporary. Blood otherwise
                // treats the arm binding as a view when passed straight to push.
                format!("move {}", self.value(item)?)
            } else {
                self.value(item)?
            };
            return Ok(format!("{recv}.push({value})"));
        }
        let values = args
            .iter()
            .map(|x| self.expr(x))
            .collect::<Result<Vec<_>, _>>()?
            .join(", ");
        Ok(format!("{recv}.{name}({values})"))
    }

    pub(super) fn integer_text(&mut self, ty: Ty<'tcx>, value: String, n: u32) -> Code {
        let out = self.unique_local(format!("baToString{n}"));
        let signed = matches!(ty.kind(), ty::Int(_));
        if wide_int(ty) {
            self.helper("baDecimal128");
            return Ok(format!("baDecimal128({value}, {signed})"));
        }
        let target = if signed { "i64" } else { "u64" };
        let source = self.ty(ty)?;
        let scalar = if source == target {
            value
        } else {
            format!("({value}).to_{target}()")
        };
        let push = if signed { "push_i64" } else { "push_u64" };
        Ok(block(&[
            format!("let {out}: str = \"\""),
            format!("std.text.{push}(mut {out}, {scalar})"),
            out,
        ]))
    }

    fn float_midpoint(
        &mut self,
        e: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        other: &'tcx Expr<'tcx>,
    ) -> Code {
        if !ty.is_floating_point() || self.check.expr_ty(other) != ty {
            return Err("midpoint argument".into());
        }
        let float = self.ty(ty)?;
        let n = e.hir_id.local_id.as_u32();
        let a = self.unique_local(format!("baMidA{n}"));
        let b = self.unique_local(format!("baMidB{n}"));
        // core computes the f32 midpoint in f64 and rounds once at the end.
        if matches!(ty.kind(), ty::Float(ty::FloatTy::F32)) {
            return Ok(block(&[
                format!("let {a}: {float} = {}", self.expr(receiver)?),
                format!("let {b}: {float} = {}", self.expr(other)?),
                format!("(({a}.to_f64() + {b}.to_f64()) * 0.5).to_f32()"),
            ]));
        }
        let hi = "8.98846567431158e307";
        Ok(block(&[
            format!("let {a}: {float} = {}", self.expr(receiver)?),
            format!("let {b}: {float} = {}", self.expr(other)?),
            format!(
                "if {a}.abs() <= {hi} && {b}.abs() <= {hi} {{ ({a} + {b}) * 0.5 }} else {{ ({a} * 0.5) + ({b} * 0.5) }}"
            ),
        ]))
    }

    // Bias positive encodings above the negatives, and reverse every bit of
    // negative encodings. Unsigned comparison then orders even NaN payloads.
    fn float_total_cmp(
        &mut self,
        e: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        left: &'tcx Expr<'tcx>,
        right: &'tcx Expr<'tcx>,
    ) -> Code {
        let sign = match ty.kind() {
            ty::Float(ty::FloatTy::F32) => "2147483648u32",
            ty::Float(ty::FloatTy::F64) => "9223372036854775808u64",
            _ => return Err("unsupported float width for total ordering".into()),
        };
        let suffix = e.hir_id.local_id.as_u32();
        let order = self.ty(self.check.expr_ty(e))?;
        let key = |bits: &str| format!("if {bits} >= {sign} {{ ~{bits} }} else {{ {bits} ^ {sign} }}");
        let x = self.unique_local(format!("baLeftBits{suffix}"));
        let y = self.unique_local(format!("baRightBits{suffix}"));
        let a = self.unique_local(format!("baLeftKey{suffix}"));
        let b = self.unique_local(format!("baRightKey{suffix}"));
        Ok(block(&[
            format!("let {x} = ({}).to_bits()", self.expr(left)?),
            format!("let {y} = ({}).to_bits()", self.expr(right)?),
            format!("let {a} = {}", key(&x)),
            format!("let {b} = {}", key(&y)),
            format!("if {a} < {b} {{ {order}.Less }} else if {a} > {b} {{ {order}.Greater }} else {{ {order}.Equal }}"),
        ]))
    }

    // Prove from rustc MIR that primitive `float::log` is exactly
    // `ln(self) / ln(base)`. The small symbolic interpreter only accepts a
    // single straight-line path made of copies, the log intrinsic and float
    // division; every other operation or effect keeps the method blocked.
    fn float_log_quotient(&self, id: DefId, ty: Ty<'tcx>) -> bool {
        use rustc_middle::mir::{self, TerminatorKind};

        #[derive(Clone, PartialEq)]
        enum Step {
            Receiver,
            Base,
            Log(Box<Step>),
            Div(Box<Step>, Box<Step>),
        }

        let tcx = self.tcx;
        let body = tcx.optimized_mir(id);
        if body.arg_count != 2 || body.return_ty() != ty {
            return false;
        }
        let mut env = HashMap::new();
        env.insert(mir::Local::from_u32(1), Step::Receiver);
        env.insert(mir::Local::from_u32(2), Step::Base);
        let operand = |env: &HashMap<mir::Local, Step>, operand: &mir::Operand<'tcx>| {
            let (mir::Operand::Move(place) | mir::Operand::Copy(place)) = operand else {
                return None;
            };
            if !place.projection.is_empty() {
                return None;
            }
            env.get(&place.local).cloned()
        };
        let mut at = mir::START_BLOCK;
        let mut visited = HashSet::new();
        loop {
            if !visited.insert(at) {
                return false;
            }
            for statement in &body[at].statements {
                match &statement.kind {
                    mir::StatementKind::StorageLive(_) | mir::StatementKind::StorageDead(_) => (),
                    mir::StatementKind::Assign(assign) => {
                        let (place, rvalue) = &**assign;
                        if !place.projection.is_empty() {
                            return false;
                        }
                        let value = match rvalue {
                            mir::Rvalue::Use(source, _) => operand(&env, source),
                            mir::Rvalue::BinaryOp(mir::BinOp::Div, operands) => {
                                let left = operand(&env, &operands.0);
                                let right = operand(&env, &operands.1);
                                match (left, right) {
                                    (Some(left), Some(right)) => {
                                        Some(Step::Div(Box::new(left), Box::new(right)))
                                    }
                                    _ => None,
                                }
                            }
                            _ => None,
                        };
                        let Some(value) = value else {
                            return false;
                        };
                        env.insert(place.local, value);
                    }
                    _ => return false,
                }
            }
            match &body[at].terminator().kind {
                TerminatorKind::Goto { target } => at = *target,
                TerminatorKind::Return => {
                    let expected = Step::Div(
                        Box::new(Step::Log(Box::new(Step::Receiver))),
                        Box::new(Step::Log(Box::new(Step::Base))),
                    );
                    return env.get(&mir::RETURN_PLACE) == Some(&expected);
                }
                TerminatorKind::Call {
                    func,
                    args,
                    destination,
                    target: Some(next),
                    ..
                } if args.len() == 1 => {
                    let ty::FnDef(callee, nested) = *func.ty(&body.local_decls, tcx).kind() else {
                        return false;
                    };
                    let nested = nested.skip_binder();
                    let intrinsic = tcx.intrinsic(callee).is_some_and(|intrinsic| {
                        intrinsic.name == sym::log && nested.type_at(0) == ty
                    });
                    if !intrinsic || !destination.projection.is_empty() {
                        return false;
                    }
                    let Some(input) = operand(&env, &args[0].node) else {
                        return false;
                    };
                    env.insert(destination.local, Step::Log(Box::new(input)));
                    at = *next;
                }
                _ => return false,
            }
        }
    }

    fn float_method(
        &mut self,
        e: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
        id: DefId,
    ) -> Option<Code> {
        if matches!(name, "to_be_bytes" | "to_le_bytes" | "to_ne_bytes") && args.is_empty() {
            return Some(self.encode_bytes(e, ty, receiver, name));
        }
        if name == "total_cmp" && let [right] = args {
            return Some(self.float_total_cmp(e, ty, receiver, right));
        }
        // Mirrors core::num::f64::midpoint exactly: the branch on the
        // overflow-safe halves is part of the definition, so the bits match
        // for every input including infinities and NaN.
        if name == "midpoint"
            && let [other] = args
        {
            return Some(self.float_midpoint(e, ty, receiver, other));
        }
        if name == "powi" && args.len() == 1 {
            return Some((|| {
                let [exponent] = args else {
                    return Err("powi exponent".into());
                };
                if !self.check.expr_ty(exponent).is_integral() {
                    return Err("powi exponent".into());
                }
                let n = e.hir_id.local_id.as_u32();
                let base = self.unique_local(format!("baPowBase{n}"));
                let exponent_name = self.unique_local(format!("baPowExponent{n}"));
                let left = self.unique_local(format!("baPowLeft{n}"));
                let power = self.unique_local(format!("baPower{n}"));
                let float = self.ty(ty)?;
                let exponent_ty = self.ty(self.check.expr_ty(exponent))?;
                Ok(block(&[
                    format!("let {base}: {float} = {}", self.expr(receiver)?),
                    format!(
                        "let {exponent_name}: {exponent_ty} = {}",
                        self.expr(exponent)?
                    ),
                    // Square and multiply like the compiler's own powi, so the bits match.
                    format!("let {left}: {exponent_ty} = {exponent_name}"),
                    format!("let {power}: {float} = 1.0"),
                    format!(
                        "while true {{\n    if {left} % 2 != 0 {{ {power} = {power} * {base} }}\n    {left} = {left} / 2\n    if {left} == 0 {{ break }}\n    {base} = {base} * {base}\n}}"
                    ),
                    format!("if {exponent_name} < 0 {{ 1.0 / {power} }} else {{ {power} }}"),
                ]))
            })());
        }
        if name == "log"
            && let [base] = args
            && self.float_log_quotient(id, ty)
        {
            return Some((|| {
                let n = e.hir_id.local_id.as_u32();
                let x = self.unique_local(format!("baLogValue{n}"));
                let b = self.unique_local(format!("baLogBase{n}"));
                let float = self.ty(ty)?;
                let f32 = matches!(ty.kind(), ty::Float(ty::FloatTy::F32));
                let symbol = if f32 { "logf" } else { "log" };
                let receiver = self.expr(receiver)?;
                let base = self.expr(base)?;
                self.effects.needs.insert("BaFfi".into());
                Ok(block(&[
                    format!("let {x}: {float} = {receiver}"),
                    format!("let {b}: {float} = {base}"),
                    format!("BaFfi.{symbol}({x}) / BaFfi.{symbol}({b})"),
                ]))
            })());
        }
        if name == "fract" && args.is_empty() {
            return Some((|| {
                // core::f32/f64::math::fract is exactly `x - trunc(x)`. Keep
                // the subtraction in Blood rather than approximating it with
                // a host routine, preserving signs, infinities and NaNs.
                let n = e.hir_id.local_id.as_u32();
                let x = self.unique_local(format!("baFract{n}"));
                let mapped = self.ty(ty)?;
                let receiver = self.expr(receiver)?;
                Ok(block(&[
                    format!("let {x}: {mapped} = {receiver}"),
                    format!("{x} - {x}.trunc()"),
                ]))
            })());
        }
        // Rust std calls the platform libm for these, so binding the same
        // symbols keeps every bit identical on the same system.
        let c_symbol = match (name, args.len()) {
            (
                "sin" | "cos" | "exp" | "log2" | "log10" | "tan" | "asin" | "acos" | "atan"
                | "sinh" | "cosh" | "tanh" | "exp2",
                0,
            ) => Some(name),
            ("ln", 0) => Some("log"),
            ("atan2" | "hypot", 1) => Some(name),
            _ => None,
        };
        if let Some(symbol) = c_symbol
            && matches!(
                ty.kind(),
                ty::Float(ty::FloatTy::F64) | ty::Float(ty::FloatTy::F32)
            )
        {
            // f32 calls the single-precision libm symbols (sinf, ...): Rust std
            // lowers the same intrinsics to the same calls, verified bitwise
            // over edge inputs in both debug and release.
            let f32 = matches!(ty.kind(), ty::Float(ty::FloatTy::F32));
            let symbol = if f32 {
                format!("{symbol}f")
            } else {
                symbol.to_owned()
            };
            return Some((|| {
                let recv = self.expr(receiver)?;
                self.effects.needs.insert("BaFfi".into());
                Ok(match args {
                    [other] => format!("BaFfi.{symbol}({recv}, {})", self.expr(other)?),
                    _ => format!("BaFfi.{symbol}({recv})"),
                })
            })());
        }
        if name == "sin_cos"
            && args.is_empty()
            && matches!(
                ty.kind(),
                ty::Float(ty::FloatTy::F64) | ty::Float(ty::FloatTy::F32)
            )
        {
            return Some((|| {
                // The receiver appears twice, so it is evaluated once into a
                // typed local first — exactly Rust's single evaluation.
                let f32 = matches!(ty.kind(), ty::Float(ty::FloatTy::F32));
                let (sin, cos, fty) = if f32 {
                    ("sinf", "cosf", "f32")
                } else {
                    ("sin", "cos", "f64")
                };
                let n = e.hir_id.local_id.as_u32();
                let base = self.unique_local(format!("baSinCos{n}"));
                let recv = self.expr(receiver)?;
                self.effects.needs.insert("BaFfi".into());
                Ok(block(&[
                    format!("let {base}: {fty} = {recv}"),
                    format!("(BaFfi.{sin}({base}), BaFfi.{cos}({base}))"),
                ]))
            })());
        }
        let blood = match (name, args.len()) {
            ("min" | "max", 1) | ("round" | "round_ties_even" | "ceil" | "trunc" | "floor" | "sqrt", 0) => name,
            ("powf", 1) => "pow",
            ("mul_add", 2) => "fma",
            ("rem_euclid", 1) | ("clamp", 2) => "",
            _ => return None,
        };
        Some(self.float_operation(e, ty, receiver, name, blood, args))
    }

    fn optional_initializer(
        &self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)> {
        let E::MethodCall(_, slot, [init], _) = receiver.kind else {
            return None;
        };
        let method = self.check.type_dependent_def_id(receiver.hir_id)?;
        (self.is_option_method(method) && self.tcx.item_name(method).as_str() == "get_or_insert_with")
            .then_some((slot, init))
    }

    fn map_initialized_option(
        &mut self,
        e: &'tcx Expr<'tcx>,
        slot: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        mapper: &'tcx Expr<'tcx>,
    ) -> Code {
        let types = &self.program.types;
        let option = self.check.expr_ty(slot).peel_refs();
        let output = self.check.expr_ty(e);
        // A fixed place can be inspected again after initialization. Owned
        // captures would need dropping before the mapper is constructed,
        // including on a cache hit where the initializer never runs.
        if !self.local_field_place(slot)
            || types
                .option_payload(option)
                .and_then(|inner| types.option_payload(inner))
                .is_none()
            || types.borrowed(option)
            || types.borrowed(output)
            || !matches!(init.kind, E::Closure(c)
                if self.tcx.closure_captures(c.def_id).iter().all(|capture| capture.is_by_ref()))
            || !matches!(mapper.kind, E::Closure(_))
        {
            return Err("nested Option initializer".into());
        }
        let place = self.expr(slot)?;
        let option = self.ty(option)?;
        let output = self.ty(output)?;
        let n = e.hir_id.local_id.as_u32();
        let item = self.unique_local(format!("baPayload{n}"));
        let mut lines = Vec::new();
        let value = self.closure(init, &[], &mut lines)?;
        lines.push(format!(
            "if !{place}.is_some() {{ {place} = {option}.Some({value}) }}"
        ));
        let mapped = self.closure(mapper, &[&item], &mut lines)?;
        lines.push(format!(
            "match {place} {{ .Some(.Some({item})) => {output}.Some({mapped}), _ => {output}.None }}"
        ));
        Ok(block(&lines))
    }

    fn optional_vec_push(
        &mut self,
        slot: &'tcx Expr<'tcx>,
        init: &'tcx Expr<'tcx>,
        item: &'tcx Expr<'tcx>,
    ) -> Code {
        let option = self.check.expr_ty(slot).peel_refs();
        let Some(vector) = self.program.types.option_payload(option) else {
            return Err("optional vector receiver".into());
        };
        let ty::Adt(def, params) = vector.kind() else {
            return Err("optional vector payload".into());
        };
        if !self.tcx.is_diagnostic_item(sym::Vec, def.did())
            || !self.program.types.global_allocator(params)
            || !self.local_field_place(slot)
            || self.program.types.borrowed(vector)
        {
            return Err("optional vector place".into());
        }
        let E::Path(_) = init.kind else {
            return Err("optional vector initializer".into());
        };
        let ty::FnDef(new, _) = *self.check.expr_ty(init).kind() else {
            return Err("optional vector initializer".into());
        };
        if self.tcx.def_kind(new) != DefKind::AssocFn
            || self.tcx.trait_of_assoc(new).is_some()
            || self.tcx.item_name(new).as_str() != "new"
            || !self.tcx.impl_of_assoc(new).is_some_and(|imp| {
                self.tcx.type_of(imp).skip_binder().ty_adt_def() == Some(*def)
            })
        {
            return Err("optional vector initializer".into());
        }
        // The empty vector is already installed if evaluating the item
        // returns early. Move the payload out only after evaluation.
        self.require_storable(vector)?;
        let place = self.expr(slot)?;
        let option_ty = self.ty(option)?;
        let elem = self.ty(params.type_at(0))?;
        let id = item.hir_id.local_id.as_u32();
        let value = self.unique_local(format!("baPushValue{id}"));
        let values = self.unique_local(format!("baPushVec{id}"));
        let payload = self.unique_local(format!("baPushPayload{id}"));
        let arg = self.value(item)?;
        Ok(block(&[
            format!("if !{place}.is_some() {{ {place} = {option_ty}.Some([]) }}"),
            format!("let {value}: {elem} = {arg}"),
            format!("let {values} = match move std.mem.replace(mut {place}, {option_ty}.None) {{ .Some({payload}) => {payload}, .None => {{ assert false }} }}"),
            format!("{values}.push({value})"),
            format!("{place} = {option_ty}.Some({values})"),
        ]))
    }

    // Methods that expose iteration order stay TODOs.
    // The receiver of `.push(..)` built as `map.entry(key).or_default()` or
    // `map.entry(key).or_insert_with(Vec::new)`: entry temporaries are
    // statement-scoped, so the chain is exact as copy-out/push/reinsert.
    // `or_insert_with` is accepted only when its closure is plainly
    // `Vec::new` or `Default::default`, whose lazy evaluation the lookup
    // fallback reproduces; any user code inside would run at a different
    // time.
    fn entry_vec_push_place(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>, String> {
        let E::MethodCall(or_seg, entry_call, or_args, _) = receiver.kind else {
            return Ok(None);
        };
        let lazy_empty = match (or_seg.ident.as_str(), or_args) {
            ("or_default", []) => true,
            ("or_insert_with", [source]) => {
                let empty_constructor = |callee: &'tcx Expr<'tcx>| {
                    matches!(callee.kind, E::Path(ref qpath)
                        if self.check.qpath_res(qpath, callee.hir_id)
                            .opt_def_id()
                            .is_some_and(|id| {
                                let path = self.tcx.def_path_str(id);
                                path.starts_with("std::vec::Vec::")
                                    && path.ends_with("::new")
                                    || path.starts_with("alloc::vec::Vec::")
                                        && path.ends_with("::new")
                                    || self.tcx.is_diagnostic_item(sym::default_fn, id)
                            }))
                };
                match source.kind {
                    // `or_insert_with(Vec::new)` hands the constructor over
                    // directly, without a closure wrapper.
                    E::Path(_) => empty_constructor(source),
                    E::Closure(closure) => {
                        let value = self.tcx.hir_body(closure.body).value;
                        matches!(value.kind, E::Call(callee, []) if empty_constructor(callee))
                    }
                    _ => false,
                }
            }
            _ => false,
        };
        if !lazy_empty {
            return Ok(None);
        }
        let Some(or_id) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(or_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(or_id).is_some()
        {
            return Ok(None);
        }
        let E::MethodCall(entry_seg, map_receiver, [key], _) = entry_call.kind else {
            return Ok(None);
        };
        if entry_seg.ident.as_str() != "entry" {
            return Ok(None);
        }
        let Some(entry_id) = self.check.type_dependent_def_id(entry_call.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(entry_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(entry_id).is_some()
        {
            return Ok(None);
        }
        let map_ty = self.check.expr_ty(map_receiver).peel_refs();
        if !self.program.types.concrete_hash_map(map_ty) {
            return Ok(None);
        }
        Ok(Some((map_receiver, key)))
    }

    pub(super) fn require_hash_bounds(&mut self, key: Ty<'tcx>) -> Result<(), String> {
        let args = self.tcx.mk_args(&[key.into()]);
        for (trait_name, bound) in [(sym::Hash, "std.Hash"), (sym::Eq, "std.Eq")] {
            let tr = self.tcx.get_diagnostic_item(trait_name).ok_or("hash key trait")?;
            if !self.trait_bound_proven(tr, key) {
                return Err("hash key bound".into());
            }
            self.method_witnesses.push((rustc_span::Symbol::intern(bound), args));
        }
        Ok(())
    }

    // Trait-method identity for core/std Hasher on the SipHash support type:
    // the method must genuinely belong to the Hasher impl, not a lookalike.
    fn sip_hasher_method(&self, id: DefId, name: &str) -> bool {
        let Some(tr) = self.tcx.trait_of_assoc(id) else {
            return false;
        };
        self.tcx.crate_name(tr.krate).as_str() == "core"
            && self.tcx.item_name(tr).as_str() == "Hasher"
            && matches!(
                name,
                "finish" | "write" | "write_u8" | "write_u32" | "write_u64" | "write_str"
            )
    }

    // Lowering of the Hasher operations to the baSip support helpers. finish
    // takes &self and copies the state, so the value copy is exact; the
    // integer writes go through the native-endian byte path, matching the
    // default trait implementations of the pinned core.
    fn sip_operation(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if name == "finish" && args.is_empty() {
            self.helper("baSipFinish");
            let place = self.expr(receiver)?;
            return Ok(format!("baSipFinish({place})"));
        }
        let helper = match name {
            "write" => "baSipWrite",
            "write_u8" => "baSipWriteU8",
            "write_u32" => "baSipWriteU32",
            "write_u64" => "baSipWriteU64",
            _ => return Err("sip operation".into()),
        };
        let [value] = args else {
            return Err("sip operation arity".into());
        };
        // The receiver is a mutable borrow of the hasher place; write it in
        // place through the helper and evaluate to unit.
        let mut setup = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut setup)? else {
            return Err("sip receiver place".into());
        };
        let operand = self.expr(value)?;
        self.helper(helper);
        setup.push(format!("{helper}(mut {place}, {operand})"));
        Ok(block(&setup))
    }

    fn hash_operation(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        container: Ty<'tcx>,
        method: &str,
        arguments: &'tcx [Expr<'tcx>],
    ) -> Code {
        let ty::Adt(_, params) = container.kind() else {
            return Err("hash container shape".into());
        };
        let types = &self.program.types;
        let map = types.hash_map(container);
        let key_type = params.type_at(0);
        let abstract_key = matches!(key_type.kind(), ty::Param(_));
        if abstract_key && !arguments.is_empty() {
            // Borrow<Q> can select a different hashing and equality contract.
            // Both Map and Set represent only a lookup by the stored key type.
            if let [lookup] = arguments
                && method != "insert"
                && self.check.expr_ty_adjusted(lookup).peel_refs() != key_type
            {
                return Err("hash lookup key".into());
            }
            self.require_hash_bounds(key_type)?;
        } else if !abstract_key && (!types.hash_key(key_type) || !types.cloneable_data(key_type)) {
            return Err("hash container key".into());
        }

        // Rust returns the displaced entry. Capture the destination first,
        // then evaluate both operands before changing the collection.
        if let (true, "insert", [key, value]) = (map, method, arguments) {
            let value_type = params.type_at(1);
            if !types.cloneable_data(value_type) {
                return Err("hash insert value".into());
            }
            let mut setup = Vec::new();
            let destination = self.exclusive_place(receiver, &mut setup)?
                .ok_or("hash insert receiver")?;
            let key_local = self.unique_local("baMapKey".into());
            let value_local = self.unique_local("baMapValue".into());
            let displaced = self.unique_local("baDisplaced".into());
            for (local, ty, expr) in [(&key_local, key_type, key), (&value_local, value_type, value)] {
                let ty = self.ty(ty)?;
                let operand = self.direct_value(expr)?;
                setup.push(format!("let {local}: {ty} = {operand}"));
            }
            setup.push(format!("let {displaced} = {destination}.remove({key_local})"));
            let key_local = if abstract_key { format!("move {key_local}") } else { key_local };
            setup.push(format!("{destination}.insert({key_local}, {value_local})"));
            setup.push(displaced);
            return Ok(block(&setup));
        }

        let unsupported = || {
            let kind = if map { "HashMap" } else { "HashSet" };
            format!("method std::collections::{kind}::{method}")
        };
        match arguments {
            [] if matches!(method, "clear" | "len" | "is_empty") => {
                Ok(format!("{}.{method}()", self.expr(receiver)?))
            }
            [key] => {
                let collection = self.expr(receiver)?;
                if !map && method == "insert" {
                    return Ok(format!("{collection}.insert({})", self.value(key)?));
                }
                let lookup = self.expr(key)?;
                match (map, method) {
                    (true, "get") => {
                        if !types.cloneable_data(params.type_at(1)) {
                            return Err("hash get value".into());
                        }
                        Ok(format!("(try {collection}.get({lookup})).ok()"))
                    }
                    (true, "contains_key") | (false, "contains") =>
                        Ok(format!("{collection}.contains({lookup})")),
                    (_, "remove") => Ok(format!("{collection}.remove({lookup})")),
                    _ => Err(unsupported()),
                }
            }
            _ => Err(unsupported()),
        }
    }

    fn float_operation(
        &mut self,
        e: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        blood: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let mapped = self.ty(ty)?;
        let mut lines = Vec::new();
        let mut names = Vec::new();
        for (i, arg) in std::iter::once(receiver).chain(args).enumerate() {
            let var = self.unique_local(format!("baFloat{}_{i}", e.hir_id.local_id.as_u32()));
            lines.push(format!("let {var}: {mapped} = {}", self.expr(arg)?));
            names.push(var);
        }
        let result = match (name, names.as_slice()) {
            ("clamp", [x, low, high]) => {
                lines.push(format!("assert {low} <= {high}"));
                format!(
                    "if {x} < {low} {{ {low} }} else if {x} > {high} {{ {high} }} else {{ {x} }}"
                )
            }
            ("rem_euclid", [x, y]) => {
                let rem = self.unique_local(format!("baRem{}", e.hir_id.local_id.as_u32()));
                lines.push(format!("let {rem}: {mapped} = {x} % {y}"));
                format!("if {rem} < 0.0{mapped} {{ {rem} + {y}.abs() }} else {{ {rem} }}")
            }
            (_, [x, rest @ ..]) => format!("{x}.{blood}({})", rest.join(", ")),
            _ => return Err("float operation arguments".into()),
        };
        lines.push(result);
        Ok(block(&lines))
    }

    // Iterate symbolic lengths and unroll short fixed arrays in Rust order.
    fn array_map(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: Option<&'tcx Expr<'tcx>>,
        element: Ty<'tcx>,
        callback: &'tcx Expr<'tcx>,
    ) -> Code {
        let ty::Array(output, len) = *self.check.expr_ty(e).kind() else {
            return Err("array map result".into());
        };
        if matches!(self.check.expr_ty(callback).kind(), ty::FnDef(..))
            && !matches!(callback.kind, E::Path(_))
        {
            // Even an empty array evaluates the callback expression.
            return Err("effectful array callback".into());
        }
        if let ty::ConstKind::Param(length) = len.kind() {
            let length = type_param_name(length.name, length.index);
            if self.program.types.borrowed(element) || self.program.types.borrowed(output) {
                return Err("array map element".into());
            }
            let suffix = e.hir_id.local_id.as_u32();
            let source = self.unique_local(format!("baArray{suffix}"));
            let input = self.ty(element)?;
            let output_text = self.ty(output)?;
            let mut lines = Vec::new();
            if let Some(receiver) = receiver {
                let receiver_value = if self.check.expr_ty(receiver).is_ref() {
                    format!("({}).to_vec()", self.expr(receiver)?)
                } else {
                    // Explicit dereferences and Copy places follow the same
                    // ownership rules as ordinary by-value arguments.
                    self.value(receiver)?
                };
                lines.push(format!(
                    "let {source}: Vec<{input}> = move {receiver_value}"
                ));
                lines.push(format!(
                    "assert {source}.len() == BaConst_usize.value<{length}>()"
                ));
            }
            let item = self.unique_local(format!("baItem{suffix}"));
            let value = self.iterator_callback(callback, &[item.as_str()], &mut lines)?;
            let out = self.unique_local(format!("baArrayOut{suffix}"));
            let mapped = self.unique_local(format!("baMapped{suffix}"));
            lines.push(format!("let {out}: Vec<{output_text}> = []"));
            let iteration = if receiver.is_some() {
                format!("move {source}")
            } else {
                format!("0..BaConst_usize.value<{length}>()")
            };
            lines.push(format!(
                "for {item} in {iteration} {{
let {mapped}: {output_text} = {value}
{out}.push(move {mapped})
}}"
            ));
            lines.push(out);
            return Ok(block(&lines));
        }
        let len = crate::types::array_len(self.tcx, len).ok_or("array map length")?;
        if len > 16 || !self.plain_copy_data(element) || self.program.types.borrowed(output) {
            return Err("array map element".into());
        }
        let suffix = e.hir_id.local_id.as_u32();
        let source = self.unique_local(format!("baArray{suffix}"));
        let mapped = self.ty(element)?;
        let mut lines = Vec::new();
        if let Some(receiver) = receiver {
            lines.push(format!(
                "let {source}: [{mapped}; {len}] = {}",
                self.expr(receiver)?
            ));
        }
        // Construct the callback once. A move closure can mutate its captured
        // state across invocations, including when from_fn supplies indices.
        let item = self.unique_local(format!("baItem{suffix}"));
        let value = self.iterator_callback(callback, &[item.as_str()], &mut lines)?;
        let mut items = Vec::new();
        for i in 0..len {
            let result = self.unique_local(format!("baMapped{suffix}_{i}"));
            let input = if receiver.is_some() {
                format!("{source}[{i}]")
            } else {
                i.to_string()
            };
            let body = [format!("let {item}: {mapped} = {input}"), value.clone()];
            lines.push(format!(
                "let {result}: {} = {}",
                self.ty(output)?,
                block(&body)
            ));
            items.push(result);
        }
        lines.push(format!("[{}]", items.join(", ")));
        Ok(block(&lines))
    }

    // A reverse merge can compare keys in a different order from Rust.
    // Accept a local comparator only when every expression is total and
    // effect-free. In particular a field read must not invoke Deref.
    fn panic_free_key_cmp(&self, method: DefId, cmp: DefId) -> bool {
        struct Scan<'a, 'tcx> {
            check: &'a ty::TypeckResults<'tcx>,
            cmp: DefId,
            pure: bool,
        }
        impl<'tcx> hir::intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, expr: &'tcx Expr<'tcx>) {
                let builtin = self.check.expr_adjustments(expr).iter().all(|adjustment| {
                    matches!(adjustment.kind, Adjust::Deref(DerefAdjustKind::Builtin) | Adjust::Borrow(_))
                });
                let scalar = |operand: &Expr<'_>| {
                    let ty = self.check.expr_ty(operand).peel_refs();
                    ty.is_integral() || ty.is_bool() || ty.is_char() || ty.is_str()
                };
                self.pure &= builtin && match expr.kind {
                    E::Lit(_) | E::Field(..) | E::DropTemps(_) | E::Use(..)
                    | E::AddrOf(_, hir::Mutability::Not, _) | E::If(..) => true,
                    E::Block(block, _) => block.stmts.is_empty(),
                    E::Path(ref path) => matches!(
                        self.check.qpath_res(path, expr.hir_id),
                        Res::Local(_) | Res::Def(DefKind::Ctor(..), _)
                    ),
                    E::Binary(op, left, right) => op.node.is_comparison()
                        && self.check.type_dependent_def_id(expr.hir_id).is_none()
                        && scalar(left) && scalar(right),
                    E::MethodCall(_, receiver, [other], _) => {
                        self.check.type_dependent_def_id(expr.hir_id) == Some(self.cmp)
                            && scalar(receiver) && scalar(other)
                    }
                    _ => false,
                };
                if self.pure {
                    hir::intravisit::walk_expr(self, expr);
                }
            }
        }
        let Some(local) = method.as_local() else {
            return false;
        };
        let mut scan = Scan { check: self.tcx.typeck(local), cmp, pure: true };
        hir::intravisit::Visitor::visit_expr(&mut scan, self.tcx.hir_body_owned_by(local).value);
        scan.pure
    }

    // Prove the comparison used for one ordered key. Scalar keys use their
    // primitive ordering. Local custom Ord implementations are called exactly
    // as rustc resolves them, but only when their translated body cannot
    // mutate, panic or perform external effects: the backward merge may order
    // those pure comparisons differently from std's private merge iterator.
    fn ordered_key_comparison(
        &mut self,
        key: Ty<'tcx>,
        left: &str,
        right: &str,
        operands: &[&'tcx Expr<'tcx>],
        suffix: u32,
    ) -> Result<(Vec<String>, String, String), String> {
        if self.blood_ordered(key) {
            return Ok((Vec::new(), format!("{left} > {right}"), format!("{left} == {right}")));
        }
        let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
        let clone = self.tcx.lang_items().clone_fn().ok_or("missing Clone")?;
        if !self.program.types.snapshot_cloneable_data(key)
            || self.handwritten_clone(key)
            || !matches!(ty::Instance::try_resolve(self.tcx, env, clone, self.tcx.mk_args(&[key.into()])), Ok(Some(_)))
        {
            return Err("map append requires an inert key snapshot".into());
        }
        let tcx = self.tcx;
        let ord = tcx
            .get_diagnostic_item(sym::Ord)
            .ok_or("map append key Ord")?;
        let cmp = tcx
            .associated_items(ord)
            .in_definition_order()
            .find(|item| item.name().as_str() == "cmp")
            .map(|item| item.def_id)
            .ok_or("map append key Ord::cmp")?;
        let args = tcx.mk_args(&[key.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, cmp, args)
            .ok()
            .flatten()
            .ok_or("map append key Ord::cmp")?;
        if !instance.def_id().is_local() {
            return Err("map append key Ord::cmp".into());
        }
        let key_call = self.call_key(instance.def_id(), instance.args)?;
        let Some(function) = self.program.functions.get(&key_call) else {
            return Err("map append key Ord::cmp".into());
        };
        if function.todo.is_some()
            || !self.panic_free_key_cmp(instance.def_id(), cmp)
            || !function.effects.mutable.is_empty()
            || !function.effects.fails.is_empty()
            || !function.effects.needs.is_empty()
        {
            return Err("map append key Ord::cmp effects".into());
        }
        let lk = self.unique_local(format!("baAppendKeyL{suffix}"));
        let rk = self.unique_local(format!("baAppendKeyR{suffix}"));
        let order = self.unique_local(format!("baAppendOrder{suffix}"));
        let key_ty = self.ty(key)?;
        let left_arg = format!("({lk}).clone()");
        let right_arg = format!("({rk}).clone()");
        let call = self.invoke_instantiated(
            key_call,
            operands,
            None,
            None,
            Some(&[&left_arg, &right_arg]),
            None,
        )?;
        let setup = vec![
            format!("let {lk}: {key_ty} = ({left}).clone()"),
            format!("let {rk}: {key_ty} = ({right}).clone()"),
            format!("let {order} = {call}"),
        ];
        let greater = format!("match {order} {{ .Greater => true, _ => false }}");
        let equal = format!("match {order} {{ .Equal => true, _ => false }}");
        Ok((setup, greater, equal))
    }

    // BTreeMap equality compares lengths and then key/value pairs in sorted
    // iteration order. The sorted-vector representation has the same order;
    // each element comparison dispatches to the exact PartialEq implementation
    // selected by rustc, including handwritten float equality below Value.
    fn tree_map_equality(
        &mut self,
        e: &'tcx Expr<'tcx>,
        receiver: &'tcx Expr<'tcx>,
        map: Ty<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        if args.len() != 1 || self.check.expr_ty(&args[0]).peel_refs() != map {
            return Err("tree map equality operands".into());
        }
        let ty::Adt(_, params) = map.kind() else {
            return Err("tree map equality receiver".into());
        };
        let (key, value) = (params.type_at(0), params.type_at(1));
        let Some(clone_method) = self.tcx.lang_items().clone_fn() else {
            return Err("Clone::clone".into());
        };
        for part in [key, value] {
            if !self.program.types.cloneable_data(part)
                || self.handwritten_clone_in_tree(part, clone_method, 0, &mut HashSet::new())
            {
                return Err("tree map equality data is not clone-inert".into());
            }
        }
        let n = e.hir_id.local_id.as_u32();
        let [left, right, at, equal, same] = ["L", "R", "At", "Eq", "Same"]
            .map(|part| self.unique_local(format!("baTreeEq{part}{n}")));
        let pair_ty = format!("({}, {})", self.ty(key)?, self.ty(value)?);
        let key_test = self.typed_equality_test(
            &[receiver, &args[0]],
            key,
            &format!("({left}[{at}]).0"),
            &format!("({right}[{at}]).0"),
        )?;
        let value_test = self.typed_equality_test(
            &[receiver, &args[0]],
            value,
            &format!("({left}[{at}]).1"),
            &format!("({right}[{at}]).1"),
        )?;
        Ok(block(&[
            format!("let {left}: Vec<{pair_ty}> = {}", self.expr(receiver)?),
            format!("let {right}: Vec<{pair_ty}> = {}", self.expr(&args[0])?),
            format!("let {equal}: bool = {left}.len() == {right}.len()"),
            format!("let {at}: u64 = 0"),
            format!(
                "while {equal} && {at} < {left}.len() {}",
                block(&[
                    format!("let {same}: bool = {key_test}"),
                    format!(
                        "if {same} {}",
                        block(&[format!("{same} = {value_test}")])
                    ),
                    format!("if !{same} {{ {equal} = false }}"),
                    format!("{at} += 1"),
                ])
            ),
            equal,
        ]))
    }

    // Pop larger keys first and reverse once. On a tie keep the original
    // key and the value from the appended map.
    fn append_map(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        other: &'tcx Expr<'tcx>,
        key: Ty<'tcx>,
        pair_ty: &str,
    ) -> Code {
        let other = match other.kind {
            E::AddrOf(_, hir::Mutability::Mut, inner) => inner,
            _ => other,
        };
        if !self.local_field_place(receiver) || !self.local_field_place(other) {
            return Err("map append requires direct receivers".into());
        }
        let left = self.expr(receiver)?;
        let right = self.expr(other)?;
        let suffix = receiver.hir_id.local_id.as_u32();
        let [merged, li, ri, pair, discard, rev] =
            ["Merged", "Left", "Right", "Pair", "Discard", "Reverse"]
                .map(|part| self.unique_local(format!("baAppend{part}{suffix}")));
        let pop = |place: &str, target: &str| {
            format!(
                "let {target}: {pair_ty} = {}", Self::pop_nonempty(place)
            )
        };
        let (comparison_setup, greater, equal) = self.ordered_key_comparison(
            key,
            &format!("{left}[{li} - 1].0"),
            &format!("{right}[{ri} - 1].0"),
            &[receiver, other],
            suffix,
        )?;
        let pop_left = block(&[
            format!("{li} -= 1"),
            pop(&left, &pair),
            format!("{merged}.push(move {pair})"),
        ]);
        let pop_right = block(&[
            format!("{ri} -= 1"),
            pop(&right, &pair),
            format!("{merged}.push(move {pair})"),
        ]);
        let greater_key = self.unique_local(format!("baAppendGreater{suffix}"));
        let equal_key = self.unique_local(format!("baAppendEqual{suffix}"));
        let duplicate_branch = block(&[
            format!("{li} -= 1"),
            pop(&left, &discard),
            // Rust keeps the key already present in self and only the value
            // from the appended map.
            format!("{merged}.push((move {discard}.0, move {pair}.1))"),
        ]);
        let right_branch = block(&[
            format!("{ri} -= 1"),
            pop(&right, &pair),
            format!("if {equal_key} {duplicate_branch}"),
            format!("else {}", block(&[format!("{merged}.push(move {pair})")])),
        ]);
        let mut both = comparison_setup;
        both.push(format!("let {greater_key}: bool = {greater}"));
        both.push(format!("let {equal_key}: bool = {equal}"));
        both.push(format!("if {greater_key} {pop_left}"));
        both.push(format!("else {right_branch}"));
        Ok(block(&[
            format!("let {merged}: Vec<{pair_ty}> = []"),
            format!("let {li}: u64 = {left}.len()"),
            format!("let {ri}: u64 = {right}.len()"),
            format!(
                "while {li} > 0 || {ri} > 0 {}",
                block(&[
                    format!("if {li} > 0 && {ri} > 0 {}", block(&both)),
                    format!("else if {li} > 0 {pop_left}"),
                    format!("else {pop_right}"),
                ])
            ),
            format!("let {rev}: u64 = 0"),
            format!(
                "while {rev} < {merged}.len() / 2 {{
    {merged}.swap({rev}, {merged}.len() - 1 - {rev})
    {rev} += 1
}}"
            ),
            format!("{left} = move {merged}"),
        ]))
    }

    // BTreeSet::pop_first removes and returns the least element. The sorted
    // vector stores that element at index zero; removal moves it out without
    // cloning, so affine elements keep exactly one owner.
    fn pop_tree_set_first(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
    ) -> Code {
        let Some(element) = self.program.types.tree_set_parts(ty) else {
            return Err("ordered set receiver".into());
        };
        if !self.blood_ordered(element) || wide_int(element) {
            return Err(format!("unsupported ordering for {element}"));
        }
        let mut lines = Vec::new();
        let Some(recv) = self.exclusive_place(receiver, &mut lines)? else {
            return Err("ordered set pop receiver".into());
        };
        let n = receiver.hir_id.local_id.as_u32();
        let result = self.unique_local(format!("baSetPop{n}"));
        let first = self.unique_local(format!("baSetFirst{n}"));
        let element_ty = self.ty(element)?;
        let remove_first = format!(
            "match (try {recv}.remove(0)) {{ .Ok(v) => v, .Err(_) => {{ assert false }} }}"
        );
        lines.extend([
            format!("let {result}: Option<{element_ty}> = .None"),
            format!(
                "if {recv}.len() > 0 {}",
                block(&[
                    format!("let {first}: {element_ty} = {remove_first}"),
                    format!("{result} = .Some({first})"),
                ])
            ),
            result,
        ]);
        Ok(block(&lines))
    }

    fn edit_tree_set(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        ty: Ty<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let Some(element) = self.program.types.tree_set_parts(ty) else {
            return Err("ordered set receiver".into());
        };
        if !self.blood_ordered(element) || wide_int(element) {
            return Err(format!("unsupported ordering for {element}"));
        }
        let mut lines = Vec::new();
        let recv = if name == "contains" {
            if !self.local_field_place(receiver) || !self.borrowed_key(&args[0], element) {
                return Err("ordered set lookup requires a stable receiver and matching key".into());
            }
            self.expr(receiver)?
        } else {
            self.exclusive_place(receiver, &mut lines)?
                .ok_or("ordered set edit receiver")?
        };
        let n = args[0].hir_id.local_id.as_u32();
        let key = self.unique_local(format!("baSetKey{n}"));
        let key_ty = self.ty(element)?;
        lines.push(format!("let {key}: {key_ty} = {}", self.expr(&args[0])?));
        let at = self.unique_local(format!("baSetAt{n}"));
        lines.push(format!("let {at}: u64 = 0u64"));
        lines.push(format!(
            "while {at} < {recv}.len() && {recv}[{at}] < {key} {{ {at} += 1u64 }}"
        ));
        let missing = format!("{at} == {recv}.len() || {recv}[{at}] != {key}");
        match name {
            "contains" => lines.push(format!("!({missing})")),
            "insert" => {
                lines.push(format!(
                    "if {missing} {{
    match (try {recv}.insert({at}, {key})) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
    true
}} else {{ false }}"
                ));
            }
            "remove" => {
                lines.push(format!(
                    "if {missing} {{ false }} else {{
    match (try {recv}.remove({at})) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
    true
}}"
                ));
            }
            _ => unreachable!(),
        }
        Ok(block(&lines))
    }

    // The receiver of a direct `map.entry(key)` chain on the standard
    // BTreeMap entry type. The entry object itself is temporary; only the
    // statement-scoped continuation may consume it.
    fn tree_entry_place(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>, String> {
        let E::MethodCall(entry_seg, map_receiver, [key], _) = receiver.kind else {
            return Ok(None);
        };
        if entry_seg.ident.as_str() != "entry" {
            return Ok(None);
        }
        let Some(entry_id) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(entry_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(entry_id).is_some()
        {
            return Ok(None);
        }
        let map_ty = self.check.expr_ty(map_receiver).peel_refs();
        if !self.program.types.tree_map(map_ty) {
            return Ok(None);
        }
        Ok(Some((map_receiver, key)))
    }

    // `map.entry(key).and_modify(callback)` as the receiver of or_insert:
    // the chained form. Returns the map receiver, the key and the callback.
    fn hash_entry_modify_chain(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>, String> {
        let E::MethodCall(modify_seg, entry_call, [callback], _) = receiver.kind else {
            return Ok(None);
        };
        if modify_seg.ident.as_str() != "and_modify" {
            return Ok(None);
        }
        let Some(modify_id) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(modify_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(modify_id).is_some()
        {
            return Ok(None);
        }
        let Some((map_receiver, key)) = self.hash_entry_place(entry_call)? else {
            return Ok(None);
        };
        Ok(Some((map_receiver, key, callback)))
    }

    // Write-ordering scan for chained entry closures: every write through
    // the entry parameter must sit in the closure's final statement. Within
    // one statement the write is atomic with respect to panics in both
    // semantics — evaluation completes before the single store — so no
    // trap can expose a partially mutated map value, which makes the
    // copy-out/deferred-writeback indistinguishable from Rust's &mut.
    fn entry_writes_final_only(&self, closure: &hir::Closure<'_>) -> bool {
        let body = self.tcx.hir_body(closure.body);
        let Some(param) = body.params.first() else {
            return false;
        };
        let PatKind::Binding(hir::BindingMode::NONE, entry_key, _, None) = param.pat.kind else {
            return false;
        };
        struct Scan {
            writes: Vec<hir::HirId>,
        }
        impl<'v> hir::intravisit::Visitor<'v> for Scan {
            fn visit_expr(&mut self, expr: &'v hir::Expr<'v>) {
                if let hir::ExprKind::Assign(lhs, ..) | hir::ExprKind::AssignOp(_, lhs, ..) =
                    expr.kind
                {
                    let mut base = lhs;
                    while let hir::ExprKind::Unary(hir::UnOp::Deref, inner) = base.kind {
                        base = inner;
                    }
                    if matches!(base.kind, hir::ExprKind::Path(_)) {
                        self.writes.push(base.hir_id);
                    }
                }
                hir::intravisit::walk_expr(self, expr);
            }
        }
        let mut scan = Scan { writes: Vec::new() };
        hir::intravisit::Visitor::visit_expr(&mut scan, body.value);
        let mut write_spans = Vec::new();
        for base_id in scan.writes {
            if let hir::Node::Expr(base_expr) = self.tcx.hir_node(base_id)
                && let hir::ExprKind::Path(ref qpath) = base_expr.kind
                && let Res::Local(binding) = self.check.qpath_res(qpath, base_id)
                && binding == entry_key
            {
                write_spans.push(base_expr.span);
            }
        }
        if write_spans.is_empty() {
            return true;
        }
        let hir::ExprKind::Block(blk, _) = body.value.kind else {
            return false;
        };
        let Some(last) = blk.stmts.last() else {
            return false;
        };
        write_spans.iter().all(|span| last.span.contains(*span))
    }

    // The same immediate-chain shape for concrete hash maps: the Entry
    // object never escapes — the receiver chain is `map.entry(key)`
    // directly under and_modify, both methods genuinely std.
    fn hash_entry_place(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>, String> {
        let E::MethodCall(entry_seg, map_receiver, [key], _) = receiver.kind else {
            return Ok(None);
        };
        if entry_seg.ident.as_str() != "entry" {
            return Ok(None);
        }
        let Some(entry_id) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(entry_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(entry_id).is_some()
        {
            return Ok(None);
        }
        let map_ty = self.check.expr_ty(map_receiver).peel_refs();
        if !self.program.types.concrete_hash_map(map_ty) {
            return Ok(None);
        }
        Ok(Some((map_receiver, key)))
    }

    // Accept only the standard BTreeMap entry methods.
    fn tree_entry_map_place(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
    ) -> Result<Option<(&'tcx Expr<'tcx>, &'tcx Expr<'tcx>)>, String> {
        let E::MethodCall(or_seg, entry_call, [], _) = receiver.kind else {
            return Ok(None);
        };
        if or_seg.ident.as_str() != "or_default" {
            return Ok(None);
        }
        let Some(or_id) = self.check.type_dependent_def_id(receiver.hir_id) else {
            return Ok(None);
        };
        if !matches!(self.tcx.crate_name(or_id.krate).as_str(), "std" | "alloc")
            || self.tcx.trait_of_assoc(or_id).is_some()
        {
            return Ok(None);
        }
        self.tree_entry_place(entry_call)
    }

    // Both consumers have an inert empty default. Insert it before evaluating
    // any arguments to push or insert, including those that can return early.
    fn edit_tree_entry(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        map_receiver: &'tcx Expr<'tcx>,
        outer_key: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let container = self.check.expr_ty(receiver).peel_refs();
        let ty::Adt(def, params) = container.kind() else {
            return Err("map entry container".into());
        };
        let outer_ty = self.check.expr_ty(map_receiver).peel_refs();
        let ty::Adt(_, outer_params) = outer_ty.kind() else {
            return Err("map entry edit receiver".into());
        };
        let outer_key_ty = outer_params.type_at(0);
        let outer_value_ty = outer_params.type_at(1);
        if outer_value_ty != container
            || !self.blood_ordered(outer_key_ty)
            || wide_int(outer_key_ty)
            || !self.program.types.is_copy(outer_key_ty)
            || !self.program.types.snapshot_cloneable_data(container)
        {
            return Err("map entry edit requires ordered snapshot data".into());
        }
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(map_receiver, &mut lines)? else {
            return Err("map entry edit receiver".into());
        };
        let outer_key_blood = self.ty(outer_key_ty)?;
        let inner_blood = self.ty(container)?;
        let suffix = receiver.hir_id.local_id.as_u32();
        let ok = self.unique_local(format!("baOuterKey{suffix}"));
        let at = self.unique_local(format!("baOuterAt{suffix}"));
        let empty = self.unique_local(format!("baOuterEmpty{suffix}"));
        lines.push(format!("let {ok}: {outer_key_blood} = {}", self.expr(outer_key)?));
        lines.push(format!("let {at}: u64 = 0"));
        lines.push(format!(
            "while {at} < {place}.len() && {place}[{at}].0 < {ok} {{ {at} = {at} + 1 }}"
        ));
        lines.push(format!(
            "if !({at} < {place}.len() && {place}[{at}].0 == {ok}) {{
    let {empty}: {inner_blood} = []
    match (try {place}.insert({at}, ({ok}, {empty}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}
}}"
        ));
        let cur = self.unique_local(format!("baInnerContainer{suffix}"));
        let result = if self.tcx.is_diagnostic_item(sym::Vec, def.did()) && let [item] = args {
            let element = self.ty(params.type_at(0))?;
            let value = self.unique_local(format!("baInnerItem{suffix}"));
            lines.push(format!("let {value}: {element} = {}", self.expr(item)?));
            lines.push(format!("let {cur}: {inner_blood} = ({place}[{at}].1).clone()"));
            lines.push(format!("{cur}.push({value})"));
            "()".to_owned()
        } else if self.program.types.tree_map(container) && args.len() == 2 {
            let key = params.type_at(0);
            if !self.blood_ordered(key) || wide_int(key) {
                return Err("map entry edit requires ordered snapshot data".into());
            }
            let key_blood = self.ty(key)?;
            let value_blood = self.ty(params.type_at(1))?;
            let ik = self.unique_local(format!("baInnerKey{suffix}"));
            let iv = self.unique_local(format!("baInnerValue{suffix}"));
            let iat = self.unique_local(format!("baInnerAt{suffix}"));
            let old = self.unique_local(format!("baInnerOld{suffix}"));
            let pair = self.unique_local(format!("baInnerPair{suffix}"));
            lines.push(format!("let {ik}: {key_blood} = {}", self.expr(&args[0])?));
            lines.push(format!("let {iv}: {value_blood} = {}", self.expr(&args[1])?));
            lines.push(format!("let {cur}: {inner_blood} = ({place}[{at}].1).clone()"));
            lines.push(format!("let {iat}: u64 = 0"));
            lines.push(format!(
                "while {iat} < {cur}.len() && {cur}[{iat}].0 < {ik} {{ {iat} = {iat} + 1 }}"
            ));
            lines.push(format!("let {old} = Option<{value_blood}>.None"));
            lines.push(format!(
                "if {iat} < {cur}.len() && {cur}[{iat}].0 == {ik} {{
    let {pair} = match (try {cur}.remove({iat})) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}
    {old} = Option<{value_blood}>.Some({pair}.1)
}}"
            ));
            lines.push(format!(
                "match (try {cur}.insert({iat}, ({ik}, move {iv}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"
            ));
            old
        } else {
            return Err("unsupported map entry edit".into());
        };
        lines.push(format!("{place}[{at}] = ({ok}, {cur})"));
        lines.push(result);
        Ok(block(&lines))
    }

    // A heterogeneous Borrow lookup can use a different ordering even if
    // both key types have the same Blood representation.
    fn borrowed_key(&self, query: &Expr<'tcx>, key: Ty<'tcx>) -> bool {
        matches!(self.check.expr_ty_adjusted(query).kind(),
            ty::Ref(_, inner, hir::Mutability::Not)
                if self.tcx.erase_and_anonymize_regions(*inner)
                    == self.tcx.erase_and_anonymize_regions(key))
    }

    // Keep pairs in ascending key order, as BTreeMap iteration requires.
    pub(super) fn edit_map(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        map: Ty<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let mut root = receiver;
        while let E::Field(base, _) = root.kind {
            root = base;
        }
        let ty::Adt(_, params) = map.kind() else {
            return Err("map edit receiver".into());
        };
        let (key, value) = (params.type_at(0), params.type_at(1));
        if name == "insert"
            && let Some((map_receiver, outer_key)) = self.tree_entry_map_place(receiver)?
        {
            return self.edit_tree_entry(receiver, map_receiver, outer_key, args);
        }
        if name == "append" {
            if map.has_param() || wide_int(key) || !self.program.types.snapshot_cloneable_data(value) {
                return Err("map append requires inert comparisons and drops".into());
            }
            let pair = format!("({}, {})", self.ty(key)?, self.ty(value)?);
            return self.append_map(receiver, &args[0], key, &pair);
        }
        let nested_read = matches!(name, "contains_key" | "get" | "get_key_value" | "index")
            && matches!(receiver.kind, E::Index(outer, _, _) if self.program.types.tree_map(self.check.expr_ty(outer).peel_refs()))
            && self.program.types.snapshot_cloneable_data(map);
        if !self.blood_ordered(key) || wide_int(key) || (!nested_read && !matches!(root.kind, E::Path(_))) {
            return Err("map edit requires a direct receiver and an ordered scalar key".into());
        }
        // The standard Index impl takes a borrowed key. A downstream
        // impl with a local index type can have arbitrary behavior.
        if name == "index" && ((map.has_param() && !self.borrowed_key(&args[0], key))
            || !self.check.expr_ty_adjusted(&args[0]).is_ref()
            || (!nested_read && !self.local_field_place(receiver))
            || !self.program.types.snapshot_cloneable_data(value))
        {
            return Err("map index requires a snapshot".into());
        }
        let query = self.check.expr_ty_adjusted(&args[0]).peel_refs();
        let (key_ty, value_ty) = (self.ty(key)?, self.ty(value)?);
        let query_ty = self.ty(query)?;
        // String only implements Borrow<str> and Borrow<String>. Both erase to
        // text, so a generic borrowed-key query has the same representation.
        let text_query = key
            .ty_adt_def()
            .is_some_and(|d| self.tcx.is_lang_item(d.did(), LangItem::String))
            && matches!(query.kind(), ty::Param(_));
        if query_ty != key_ty && !text_query {
            return Err("map key type".into());
        }
        // A view grants write access, so require an identity query or the
        // String/str Borrow representation, not merely matching Blood types.
        let loan = matches!(name, "optional_loan" | "required_loan");
        if loan {
            let text = key.ty_adt_def().is_some_and(|def| self.tcx.is_lang_item(def.did(), LangItem::String))
                && (query.is_str() || matches!(query.kind(), ty::Param(p)
                    if self.program.functions[&self.key].text_queries.contains(&p.index)));
            if (key != query && !text) || self.check.expr_ty(&args[0]).peel_refs() != query {
                return Err("custom map loan query".into());
            }
        }
        let suffix = receiver.hir_id.local_id.as_u32();
        let [k, v, at, old, pair] = ["Key", "Value", "At", "Old", "Pair"]
            .map(|part| self.unique_local(format!("baMap{part}{suffix}")));
        let mut lines = Vec::new();
        // Read-only lookups may be chained through another map projection.
        // Materialize such a receiver once: repeating the projection would
        // repeat its bounds checks and key effects, while moving an owned
        // temporary is unobservable for snapshot data. Direct places keep
        // their original storage for later writes.
        let recv = if !nested_read {
            self.expr(receiver)?
        } else {
            let held = self.unique_local(format!("baMapRead{suffix}"));
            lines.push(format!("let {held}: {} = {}", self.ty(map)?, self.expr(receiver)?));
            held
        };
        lines.push(format!("let {k}: {key_ty} = {}", self.expr(&args[0])?));
        if let Some(value) = args.get(1) {
            lines.push(format!("let {v}: {value_ty} = {}", self.expr(value)?));
        }
        lines.push(format!("let {at}: u64 = 0"));
        lines.push(format!(
            "while {at} < {recv}.len() && {recv}[{at}].0 < {k} {{ {at} = {at} + 1 }}"
        ));
        let found = format!("{at} < {recv}.len() && {recv}[{at}].0 == {k}");
        if loan {
            let view = format!("{recv}[{at}..{at} + 1]");
            if name == "optional_loan" {
                lines.push(format!("if {found} {{ .Some({view}) }} else {{ .None }}"));
            } else {
                lines.push(format!("assert {found}"));
                lines.push(view);
            }
            return Ok(block(&lines));
        }
        if name == "contains_key" {
            lines.push(found);
            return Ok(block(&lines));
        }
        if name == "get" {
            lines.push(format!(
                "if {found} {{ Option<{value_ty}>.Some(({recv}[{at}].1).clone()) }} else {{ Option<{value_ty}>.None }}"
            ));
            return Ok(block(&lines));
        }
        if name == "get_key_value" {
            lines.push(format!(
                "if {found} {{ Option<({key_ty}, {value_ty})>.Some((({recv}[{at}].0).clone(), ({recv}[{at}].1).clone())) }} else {{ Option<({key_ty}, {value_ty})>.None }}"
            ));
            return Ok(block(&lines));
        }
        if name == "index" {
            lines.push(format!("assert {found}"));
            lines.push(format!("({recv}[{at}].1).clone()"));
            return Ok(block(&lines));
        }
        if name == "remove_entry" {
            let old_pair = self.unique_local(format!("baMapOldPair{suffix}"));
            lines.push(format!("let {old_pair} = Option<({key_ty}, {value_ty})>.None"));
            lines.push(format!(
                "if {found} {{
    let {pair} = match (try {recv}.remove({at})) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}
    {old_pair} = Option<({key_ty}, {value_ty})>.Some({pair})
}}"
            ));
            lines.push(old_pair);
            return Ok(block(&lines));
        }
        lines.push(format!("let {old} = Option<{value_ty}>.None"));
        lines.push(format!(
            "if {found} {{
    let {pair} = match (try {recv}.remove({at})) {{ .Ok(p) => p, .Err(_) => {{ assert false }} }}
    {old} = Option<{value_ty}>.Some({pair}.1)
}}"
        ));
        if name == "insert" {
            lines.push(format!("match (try {recv}.insert({at}, ({k}, move {v}))) {{ .Ok(_) => (), .Err(_) => {{ assert false }} }}"));
        }
        lines.push(old);
        Ok(block(&lines))
    }

    fn edit_string(
        &mut self,
        receiver: &'tcx Expr<'tcx>,
        name: &str,
        args: &'tcx [Expr<'tcx>],
    ) -> Code {
        let mut lines = Vec::new();
        let recv = if name == "replace_range" {
            self.vector_edit_place(receiver, &mut lines)?
        } else if matches!(receiver.kind, E::Path(_)) {
            self.expr(receiver)?
        } else {
            return Err("string edit requires a direct receiver".into());
        };
        if name == "remove" {
            let [at] = args else {
                return Err("string remove arguments".into());
            };
            let index = self.unique_local(format!("baRemoveIndex{}", at.hir_id.local_id.as_u32()));
            let width = self.unique_local(format!("baRemoveWidth{}", at.hir_id.local_id.as_u32()));
            let scalar = self.unique_local(format!("baRemoveScalar{}", at.hir_id.local_id.as_u32()));
            lines.push(format!("let {index}: u64 = {}", self.expr(at)?));
            lines.push(format!(
                "assert {index} < {recv}.len() && std.text.is_char_boundary({recv}, {index})"
            ));
            lines.push(format!("let {scalar}: u32 = std.text.scalar_at({recv}, {index})"));
            lines.push(format!(
                "let {width}: u64 = if {scalar} < 128u32 {{ 1u64 }} else if {scalar} < 2048u32 {{ 2u64 }} else if {scalar} < 65536u32 {{ 3u64 }} else {{ 4u64 }}"
            ));
            lines.push(format!(
                "{recv} = std.text.concat({recv}[0..{index}], {recv}[{index} + {width}..{recv}.len()])"
            ));
            lines.push(format!("{scalar}"));
            return Ok(block(&lines));
        }
        let (bounds, item) = match args {
            [item] => (None, item),
            [range, item] if name == "replace_range" => {
                let (start, end, valid) = if self
                    .program
                    .types
                    .usize_range_inclusive(self.check.expr_ty(range))
                {
                    // String::replace_range uses RangeBounds, not SliceIndex.
                    // An exhausted inclusive range is empty at its original
                    // start; otherwise its inclusive end is checked before
                    // incrementing, exactly as core::slice::range requires.
                    let n = range.hir_id.local_id.as_u32();
                    let held = self.unique_local(format!("baReplaceRange{n}"));
                    let end = self.unique_local(format!("baReplaceRangeEnd{n}"));
                    let len = format!("{recv}.len()");
                    lines.push(format!(
                        "let {held}: {} = {}",
                        self.ty(self.check.expr_ty(range))?,
                        self.expr(range)?
                    ));
                    lines.push(format!(
                        "let {end}: u64 = if {held}.exhausted {{ {held}.start }} else if {held}.end < {len} {{ {held}.end + 1u64 }} else {{ {held}.end }}"
                    ));
                    let valid = format!(
                        "if {held}.exhausted {{ {held}.start <= {len} }} else {{ {held}.end < {len} && {held}.start <= {end} }}"
                    );
                    (format!("{held}.start"), end, valid)
                } else {
                    self.slice_bounds(&recv, range, &mut lines)?
                };
                (Some((start, end, Some(valid))), item)
            }
            [at, item] => {
                let index = self.unique_local(format!("baIndex{}", at.hir_id.local_id.as_u32()));
                lines.push(format!("let {index}: u64 = {}", self.expr(at)?));
                (Some((index.clone(), index, None)), item)
            }
            _ => return Err("string edit arguments".into()),
        };
        // Finish both arguments before borrowing the destination for writing.
        let value = self.unique_local(format!("baText{}", item.hir_id.local_id.as_u32()));
        let arg = self.expr(item)?;
        if name == "push" {
            lines.push(format!("let {value}: u32 = {arg}"));
            lines.push(format!("std.text.push_scalar(mut {recv}, {value})"));
            return Ok(block(&lines));
        }
        let content = if name.ends_with("_str") || name == "replace_range" {
            let ty = self.check.expr_ty(item).peel_refs();
            if !ty.is_str()
                && !ty
                    .ty_adt_def()
                    .is_some_and(|d| self.tcx.is_lang_item(d.did(), LangItem::String))
            {
                return Err("custom string coercion".into());
            }
            arg
        } else {
            format!("std.text.from_scalar({arg})")
        };
        lines.push(format!("let {value}: str = {content}"));
        if let Some((start, end, valid)) = bounds {
            // Range checks happen inside replace_range, after the replacement
            // argument (which may itself return early). Slices check UTF-8.
            if let Some(valid) = valid {
                lines.push(format!("assert {valid}"));
            }
            lines.push(format!("{recv} = std.text.concat(std.text.concat({recv}[0..{start}], {value}), {recv}[{end}..{recv}.len()])"));
        } else {
            lines.push(format!("std.text.push(mut {recv}, {value})"));
        }
        Ok(block(&lines))
    }
}

impl<'tcx> Lower<'_, 'tcx> {
    // Require the compiler's built-in derive expansion for each user type.
    // A partial view can hide fields, so even a hidden field must be safe to
    // clone without invoking user code.
    pub(super) fn partial_view_clone_exact(
        &self,
        value: Ty<'tcx>,
        clone_method: DefId,
        depth: u32,
        seen: &mut HashSet<Ty<'tcx>>,
        empty_omitted: bool,
    ) -> bool {
        if depth > 64 {
            return false;
        }
        if !seen.insert(value) {
            return true;
        }
        let tcx = self.tcx;
        let mut exact = |ty| self.partial_view_clone_exact(ty, clone_method, depth + 1, seen, false);
        match *value.kind() {
            ty::Ref(_, _, hir::Mutability::Not) | ty::RawPtr(..) => true,
            ty::Tuple(fields) => fields.iter().all(exact),
            ty::Array(inner, _) => exact(inner),
            ty::Adt(def, _) if tcx.is_lang_item(def.did(), LangItem::FormatArguments) => true,
            ty::Adt(def, args) if tcx.is_lang_item(def.did(), LangItem::Option) => exact(args.type_at(0)),
            ty::Adt(def, args) => {
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                let targs = tcx.mk_args(&[value.into()]);
                let Ok(Some(instance)) = ty::Instance::try_resolve(tcx, env, clone_method, targs)
                else {
                    return false;
                };
                tcx.impl_of_assoc(instance.def_id())
                    .is_some_and(|imp| self.program.types.derived_clone(imp, clone_method))
                    && !def.has_dtor(tcx)
                    && def.all_fields().all(|field| {
                        // The private slot proof establishes outer None. Its
                        // Clone and Drop never enter the payload, even for
                        // nested options containing a shared handle.
                        if empty_omitted
                            && !self.program.types.views[&def.did()].fields.contains_key(&field.name)
                        {
                            return true;
                        }
                        exact(tcx.type_of(field.did).instantiate(tcx, args).skip_normalization())
                    })
            }
            _ => value.is_primitive(),
        }
    }

    pub(super) fn handwritten_clone(&self, ty: Ty<'tcx>) -> bool {
        self.tcx
            .lang_items()
            .clone_fn()
            .is_some_and(|method| self.handwritten_clone_in_tree(ty, method, 0, &mut HashSet::new()))
    }

    // True when any type in the tree has a handwritten local Clone impl.
    // Derived impls recurse into their fields, so only leaf handwritten
    // impls distinguish a deep structural copy from user code. Non-local
    // types use their library impls, which for the representable container
    // shapes are structural copies of cloneable contents.
    pub(super) fn handwritten_clone_in_tree(
        &self,
        value: Ty<'tcx>,
        clone_method: DefId,
        depth: u32,
        seen: &mut HashSet<Ty<'tcx>>,
    ) -> bool {
        // Clone dispatch is fixed by the instantiated type and this
        // caller's environment. A shared subtree needs a single visit,
        // even when reached through both fields and generic arguments.
        if !seen.insert(value) {
            return false;
        }
        if depth > 64 {
            return true;
        }
        let tcx = self.tcx;
        let mut scan = |ty| self.handwritten_clone_in_tree(ty, clone_method, depth + 1, seen);
        match value.kind() {
            ty::Tuple(fields) => fields.iter().any(&mut scan),
            ty::Array(inner, _) | ty::Slice(inner) => scan(*inner),
            ty::Ref(_, inner, _) => scan(*inner),
            ty::Adt(def, args) => {
                if def.did().is_local() {
                    let env = ty::TypingEnv::post_analysis(tcx, self.id);
                    let targs = tcx.mk_args(&[value.into()]);
                    if let Ok(Some(instance)) =
                        ty::Instance::try_resolve(tcx, env, clone_method, targs)
                    {
                        if instance.def_id().is_local()
                            && tcx.impl_of_assoc(instance.def_id()).is_some_and(|imp|
                                !self.program.types.derived_clone(imp, clone_method))
                            && !self.program.types.structural_clone_body(instance.def_id())
                        {
                            return true;
                        }
                    } else if value.has_non_region_param()
                        && !self.structural_clone_struct(value)
                        && let Some(owner) = tcx.lang_items().clone_trait()
                        && tcx.all_local_trait_impls(()).get(&owner).into_iter().flatten()
                            .any(|local| tcx.type_of(local.to_def_id()).instantiate_identity()
                                .skip_normalization().ty_adt_def() == Some(*def))
                    {
                        return true;
                    }
                }
                // A container such as Vec<T> reaches T only through raw
                // pointers, so its arguments are scanned as well.
                args.types().any(&mut scan)
                    || def.all_fields().any(|field| {
                        let field_ty = tcx
                            .type_of(field.did)
                            .instantiate(tcx, args)
                            .skip_normalization();
                        scan(field_ty)
                    })
            }
            _ => false,
        }
    }
}

pub(super) fn ascii_predicate(name: &str) -> Option<fn(&u8) -> bool> {
    Some(match name {
        "is_ascii" => u8::is_ascii,
        "is_ascii_digit" => u8::is_ascii_digit,
        "is_ascii_uppercase" => u8::is_ascii_uppercase,
        "is_ascii_lowercase" => u8::is_ascii_lowercase,
        "is_ascii_alphabetic" => u8::is_ascii_alphabetic,
        "is_ascii_alphanumeric" => u8::is_ascii_alphanumeric,
        "is_ascii_hexdigit" => u8::is_ascii_hexdigit,
        "is_ascii_whitespace" => u8::is_ascii_whitespace,
        "is_ascii_control" => u8::is_ascii_control,
        "is_ascii_punctuation" => u8::is_ascii_punctuation,
        "is_ascii_graphic" => u8::is_ascii_graphic,
        _ => return None,
    })
}

// Derive contiguous intervals from Rust's own ASCII tables at translation
// time. Compare the full scalar so a non-ASCII char cannot match by truncation.
pub(super) fn ascii_ranges(value: &str, predicate: fn(&u8) -> bool) -> String {
    let accepted: Vec<_> = (0..=127).filter(predicate).collect();
    let mut tests = Vec::new();
    for range in accepted.chunk_by(|a, b| *a + 1 == *b) {
        let lo = range[0];
        let hi = range[range.len() - 1];
        tests.push(if lo == hi {
            format!("{value} == {lo}")
        } else if lo == 0 {
            format!("{value} <= {hi}")
        } else {
            format!("({value} >= {lo} && {value} <= {hi})")
        });
    }
    tests.join(" || ")
}
