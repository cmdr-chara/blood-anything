mod calls;
mod constants;
mod integer;
mod iter;
mod traits;
mod wide;

use crate::program::{Call, Effects, Key, Program, normalized_signature};
use crate::types::{Code, dynamic, ident, result_parts, wide_int};
use hir::intravisit;
use hir::{
    Expr, ExprKind as E, LoopSource, MatchSource, Pat, PatExprKind, PatKind, StmtKind, UnOp,
    def::Res, def_id::DefId,
};
use rustc_ast::{AsmMacro, InlineAsmOptions, InlineAsmTemplatePiece, LitKind};
use rustc_middle::ty::adjustment::{Adjust, DerefAdjustKind};
use rustc_middle::ty::consts::ConstExt;
use rustc_middle::ty::util::IntTypeExt;
use rustc_middle::ty::{self, Ty, TyCtxt, TypeVisitableExt, TypeckResults};
use rustc_span::sym;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
pub use traits::Operation;

// Typeck results describe the generic HIR. Rebind type-bearing queries
// using the same rustc arguments that instantiated the signature.
struct Checked<'tcx> {
    raw: &'tcx TypeckResults<'tcx>,
    tcx: TyCtxt<'tcx>,
    args: Option<ty::GenericArgsRef<'tcx>>,
}

impl<'tcx> std::ops::Deref for Checked<'tcx> {
    type Target = TypeckResults<'tcx>;
    fn deref(&self) -> &Self::Target {
        self.raw
    }
}

impl<'tcx> Checked<'tcx> {
    fn instantiate<T: ty::TypeFoldable<TyCtxt<'tcx>> + Copy>(&self, value: T) -> T {
        let Some(args) = self.args else {
            return value;
        };
        let raw = ty::EarlyBinder::bind(self.tcx, value).instantiate(self.tcx, args);
        let ty = raw.skip_normalization();
        if ty.has_aliases() && !ty.has_non_region_param() && !ty.has_escaping_bound_vars() {
            return self
                .tcx
                .try_normalize_erasing_regions(ty::TypingEnv::fully_monomorphized(), raw)
                .unwrap_or(ty);
        }
        ty
    }
    fn expr_ty(&self, expr: &Expr<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.expr_ty(expr))
    }
    fn expr_ty_adjusted(&self, expr: &Expr<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.expr_ty_adjusted(expr))
    }
    fn pat_ty(&self, pat: &Pat<'_>) -> Ty<'tcx> {
        self.instantiate(self.raw.pat_ty(pat))
    }
    fn node_args(&self, site: hir::HirId) -> ty::GenericArgsRef<'tcx> {
        self.instantiate(self.raw.node_args(site))
    }
}

pub struct Lower<'a, 'tcx> {
    program: &'a Program<'tcx>,
    tcx: TyCtxt<'tcx>,
    id: DefId,
    key: Key<'tcx>,
    check: Checked<'tcx>,
    pub effects: Effects,
    pub calls: Vec<Call<'tcx>>,
    pub operations: Vec<Operation>,
    pub request: Option<Key<'tcx>>,
    prologues: Vec<String>,
    pattern_guards: RefCell<Vec<String>>,
    bindings: HashMap<hir::HirId, String>,
    origins: HashMap<hir::HirId, usize>,
    aliases: HashMap<hir::HirId, hir::HirId>,
    local_closures: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    lazy_iterators: HashMap<hir::HirId, &'tcx Expr<'tcx>>,
    writebacks: Vec<ActiveWriteback>,
    in_closure: bool,
    loop_depth: usize,
    loop_labels: HashMap<hir::HirId, usize>,
    fmt_target: Option<(hir::HirId, String)>,
    terminated_blocks: HashSet<hir::HirId>,
}

// Only discard operands that Rust itself short-circuits, including
// target-specific code guarded by a macro-expanded cfg! literal.
fn literal_condition(expr: &Expr<'_>) -> Option<bool> {
    match expr.kind {
        E::Lit(lit) if let LitKind::Bool(value) = lit.node => Some(value),
        E::DropTemps(inner) | E::Use(inner, _) => literal_condition(inner),
        E::Unary(UnOp::Not, inner) => Some(!literal_condition(inner)?),
        E::Binary(op, left, right) => match (op.node.as_str(), literal_condition(left)?) {
            ("&&", false) => Some(false),
            ("||", true) => Some(true),
            ("&&" | "||", _) => literal_condition(right),
            _ => None,
        },
        _ => None,
    }
}

fn definite_divergence(expr: &Expr<'_>) -> bool {
    match expr.kind {
        E::Ret(_) => true,
        E::Block(body, _) => {
            body.stmts.iter().any(|stmt| match stmt.kind {
                StmtKind::Expr(x) | StmtKind::Semi(x) => definite_divergence(x),
                StmtKind::Let(_) | StmtKind::Item(_) => false,
            }) || body.expr.is_some_and(definite_divergence)
        }
        E::If(cond, yes, no) => match literal_condition(cond) {
            Some(true) => definite_divergence(yes),
            Some(false) => no.is_some_and(|no| definite_divergence(no)),
            None => no.is_some_and(|no| definite_divergence(yes) && definite_divergence(no)),
        },
        E::DropTemps(inner) | E::Use(inner, _) => definite_divergence(inner),
        _ => false,
    }
}

fn block(lines: &[String]) -> String {
    format!("{{\n    {}\n}}", lines.join("\n").replace('\n', "\n    "))
}

fn string_literal(text: &str) -> Code {
    if text.contains('$') {
        return Err("string interpolation".into());
    }
    Ok(format!("{text:?}"))
}

fn literal(lit: &hir::Lit) -> Code {
    match lit.node {
        LitKind::Int(n, _) => Ok(n.get().to_string()),
        LitKind::Float(n, _) => {
            let mut value = n.to_string().replace('_', "");
            if value.ends_with('.') {
                value.push('0');
            }
            if !value.contains(['.', 'e', 'E']) {
                value.push_str(".0");
            }
            Ok(value)
        }
        LitKind::Byte(n) => Ok(n.to_string()),
        LitKind::Char(c) => Ok((c as u32).to_string()),
        LitKind::Bool(b) => Ok(b.to_string()),
        LitKind::Str(s, _) => string_literal(s.as_str()),
        _ => Err("literal".into()),
    }
}

fn wide_pattern_literal(lit: &hir::Lit, negated: bool) -> Code {
    let LitKind::Int(value, _) = lit.node else {
        return Err("128-bit pattern".into());
    };
    let bits = if negated {
        0u128.wrapping_sub(value.get())
    } else {
        value.get()
    };
    Ok(format!("({}u64, {}u64)", bits as u64, (bits >> 64) as u64))
}

pub(super) fn scalar_default(ty: Ty<'_>) -> Option<&'static str> {
    match ty.kind() {
        ty::Bool => Some("false"),
        _ if wide_int(ty) => Some("(0u64, 0u64)"),
        ty::Char | ty::Int(_) | ty::Uint(_) => Some("0"),
        ty::Float(_) => Some("0.0"),
        _ => None,
    }
}

impl<'a, 'tcx> Lower<'a, 'tcx> {
    pub fn new(program: &'a Program<'tcx>, key: Key<'tcx>) -> Self {
        let id = key.id;
        let tcx = program.types.tcx;
        let mut origins = HashMap::new();
        let mut bindings = HashMap::new();
        let mut prologues = Vec::new();
        let sig = normalized_signature(tcx, key).expect("only lower validated signatures");
        for (i, param) in tcx
            .hir_body_owned_by(id.expect_local())
            .params
            .iter()
            .enumerate()
        {
            if let PatKind::Binding(mode, binding, _, _) = param.pat.kind {
                let ty = sig.inputs()[i];
                let rebindable_shared = mode == hir::BindingMode::MUT
                    && (crate::types::shared_str(ty) || crate::types::shared_slice(ty));
                if rebindable_shared {
                    let mut local =
                        format!("{}_ba{}", tcx.hir_name(binding), binding.local_id.as_u32());
                    while program.functions[&key]
                        .params
                        .iter()
                        .any(|(param, _)| *param == local)
                    {
                        local.push('_');
                    }
                    let source = program.functions[&key].params[i].0.clone();
                    let mapped = if crate::types::shared_str(ty) {
                        "view str".into()
                    } else {
                        program
                            .types
                            .signature_type(ty)
                            .expect("validated shared reference parameter")
                    };
                    let init = source;
                    prologues.push(format!("let {local}: {mapped} = {init}"));
                    bindings.insert(binding, local);
                } else {
                    bindings.insert(binding, program.functions[&key].params[i].0.clone());
                }
                if ty.is_ref() {
                    origins.insert(binding, i);
                }
            }
        }
        Self {
            program,
            tcx,
            id,
            key,
            check: Checked {
                raw: tcx.typeck(id.expect_local()),
                tcx,
                args: key.args,
            },
            effects: program.functions[&key].effects.clone(),
            bindings,
            origins,
            aliases: HashMap::new(),
            local_closures: HashMap::new(),
            lazy_iterators: HashMap::new(),
            writebacks: Vec::new(),
            calls: Vec::new(),
            operations: Vec::new(),
            request: None,
            prologues,
            pattern_guards: RefCell::new(Vec::new()),
            in_closure: false,
            loop_depth: 0,
            loop_labels: HashMap::new(),
            fmt_target: None,
            terminated_blocks: HashSet::new(),
        }
    }

    fn ty(&self, ty: Ty<'tcx>) -> Code {
        if let ty::Param(param) = ty.kind()
            && self.program.functions[&self.key]
                .text_queries
                .contains(&param.index)
        {
            return Ok("str".into());
        }
        self.program.types.blood(ty)
    }

    fn constructor_ty(&self, ty: Ty<'tcx>) -> Code {
        let function = &self.program.functions[&self.key];
        if function.snapshot_borrows && self.program.types.shared_borrowed_output(ty) {
            return self.program.types.snapshot_type(ty);
        }
        self.ty(ty)
    }

    fn place_root(&self, expr: &Expr<'_>) -> Option<hir::HirId> {
        match expr.kind {
            E::Path(ref path) => match self.check.qpath_res(path, expr.hir_id) {
                Res::Local(id) => Some(self.aliases.get(&id).copied().unwrap_or(id)),
                _ => None,
            },
            E::DropTemps(x)
            | E::Use(x, _)
            | E::AddrOf(_, _, x)
            | E::Unary(UnOp::Deref, x)
            | E::Field(x, _)
            | E::Index(x, ..) => self.place_root(x),
            _ => None,
        }
    }

    fn fixed_local(&self, expr: &Expr<'tcx>) -> bool {
        if let E::Path(ref path) = expr.kind
            && let Res::Local(id) = self.check.qpath_res(path, expr.hir_id)
            && let hir::Node::Pat(pat) = self.tcx.hir_node(id)
            && let PatKind::Binding(mode, ..) = pat.kind
        {
            return mode.1.is_not();
        }
        false
    }

    // An index expression whose value cannot change between the place
    // evaluation and the write. Anything computed is rejected in expression
    // positions that have no way to emit the temporary exactly once.
    fn repeatable_index(&self, expr: &Expr<'tcx>) -> bool {
        match expr.kind {
            E::Lit(_) => true,
            E::Path(_) => self.fixed_local(expr),
            E::DropTemps(inner) | E::Use(inner, _) => self.repeatable_index(inner),
            _ => false,
        }
    }

    // A place that names the same storage each time it is evaluated. Rust
    // checks the indices when the borrow is taken, so test them right there.
    fn stable_place(
        &mut self,
        place: &'tcx Expr<'tcx>,
        checks: &mut Vec<String>,
    ) -> Result<bool, String> {
        match place.kind {
            E::Path(_) => Ok(self.fixed_local(place)
                && !matches!(
                    self.check.expr_ty(place).kind(),
                    ty::Ref(_, _, hir::Mutability::Mut)
                )),
            E::Field(base, _) => self.stable_place(base, checks),
            E::Index(base, index, _)
                if self.builtin_index(base, index)
                    && (matches!(index.kind, E::Lit(_)) || self.fixed_local(index)) =>
            {
                if !self.stable_place(base, checks)? {
                    return Ok(false);
                }
                checks.push(format!(
                    "assert {} < {}.len()",
                    self.expr(index)?,
                    self.expr(base)?
                ));
                Ok(true)
            }
            _ => Ok(false),
        }
    }

    // The place behind a mutable borrow, with every index evaluated once and
    // checked where Rust takes the borrow.
    fn exclusive_place(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<Option<String>, String> {
        match expr.kind {
            E::Path(_) => {
                let reference = self.check.expr_ty(expr).is_ref();
                if self.place_root(expr).is_none() || reference && !self.fixed_local(expr) {
                    return Ok(None);
                }
                self.expr(expr).map(Some)
            }
            E::AddrOf(hir::BorrowKind::Ref, _, place) => self.exclusive_place(place, lines),
            E::Unary(UnOp::Deref, place) if self.check.expr_ty(place).is_ref() => {
                self.exclusive_place(place, lines)
            }
            E::Field(base, field) if self.check.expr_ty(base).peel_refs().is_adt() => {
                let Some(base) = self.exclusive_place(base, lines)? else {
                    return Ok(None);
                };
                let name = field.as_str();
                Ok(Some(if name.starts_with(|c: char| c.is_ascii_digit()) {
                    format!("{base}.field{name}")
                } else {
                    format!("{base}.{}", ident(field))
                }))
            }
            E::Index(base, index, _)
                if self.builtin_index(base, index)
                    && self.check.expr_ty(index).peel_refs().is_integral() =>
            {
                let Some(base) = self.exclusive_place(base, lines)? else {
                    return Ok(None);
                };
                let at = self.unique_local(format!("baAt{}", index.hir_id.local_id.as_u32()));
                lines.push(format!("let {at}: u64 = {}", self.expr(index)?));
                lines.push(format!("assert {at} < {base}.len()"));
                Ok(Some(format!("{base}[{at}]")))
            }
            E::MethodCall(..) => self.mutable_slice_place_at(expr, Some(lines)),
            _ => Ok(None),
        }
    }

    // let (chunks, _) = slice.as_chunks::<N>(). Shared scalars cannot change
    // while the chunks are borrowed, so a grouped copy reads the same values.
    fn byte_chunks(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        init: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<bool, String> {
        let E::MethodCall(_, receiver, [], _) = init.kind else {
            return Ok(false);
        };
        let Some(id) = self.check.type_dependent_def_id(init.hir_id) else {
            return Ok(false);
        };
        if self.tcx.crate_name(id.krate).as_str() != "core"
            || self.tcx.item_name(id).as_str() != "as_chunks"
        {
            return Ok(false);
        }
        let PatKind::Tuple([chunks, rest], dots) = pat.kind else {
            return Ok(false);
        };
        let (PatKind::Binding(hir::BindingMode::NONE, key, _, None), PatKind::Wild, None) =
            (chunks.kind, rest.kind, dots.as_opt_usize())
        else {
            return Ok(false);
        };
        let ty::Slice(chunk) = self.check.pat_ty(chunks).peel_refs().kind() else {
            return Ok(false);
        };
        let ty::Array(element, size) = chunk.kind() else {
            return Ok(false);
        };
        let size = size.try_to_target_usize(self.tcx).unwrap_or(0);
        if size == 0 || size > 64 || scalar_default(*element).is_none() || wide_int(*element) {
            return Ok(false);
        }
        let n = init.hir_id.local_id.as_u32();
        let [source, at] = ["baBytes", "baAt"].map(|x| self.unique_local(format!("{x}{n}")));
        let name = self.local_name(key);
        lines.push(format!(
            "let {source}: [{}] = {}",
            self.ty(*element)?,
            self.expr(receiver)?
        ));
        lines.push(format!("let {name}: Vec<{}> = []", self.ty(*chunk)?));
        lines.push(format!("let {at}: u64 = 0"));
        let parts = (0..size)
            .map(|i| format!("{source}[{at} + {i}]"))
            .collect::<Vec<_>>()
            .join(", ");
        lines.push(format!(
            "while {source}.len() - {at} >= {size} {}",
            block(&[format!("{name}.push([{parts}])"), format!("{at} += {size}")])
        ));
        Ok(true)
    }

    // A derived Default builds each field from its own Default.
    fn derived_default(&self, ty: Ty<'tcx>) -> Option<String> {
        match ty.kind() {
            ty::Array(inner, len) => {
                let count = len.try_to_target_usize(self.tcx)?;
                if count == 0 || count > 64 {
                    return None;
                }
                let value = self.derived_default(*inner)?;
                Some(format!("[{}]", vec![value; count as usize].join(", ")))
            }
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.ty(args.type_at(0)).ok()?;
                Some(format!("{}.None", self.ty(ty).ok()?))
            }
            ty::Adt(def, _) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                Some("[]".into())
            }
            ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String) => {
                Some("\"\"".into())
            }
            ty::Adt(def, args) if def.is_struct() && def.did().is_local() => {
                let tcx = self.tcx;
                let method = tcx.get_diagnostic_item(rustc_span::sym::default_fn)?;
                let env = ty::TypingEnv::post_analysis(tcx, self.id);
                let instance =
                    ty::Instance::try_resolve(tcx, env, method, tcx.mk_args(&[ty.into()]))
                        .ok()??;
                if !tcx.is_automatically_derived(tcx.impl_of_assoc(instance.def_id())?) {
                    return None;
                }
                let fields = def
                    .all_fields()
                    .map(|field| {
                        let value =
                            self.derived_default(field.ty(tcx, args).skip_normalization())?;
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
            _ if ty.is_numeric() && !wide_int(ty) || ty.is_bool() || ty.is_char() => {
                scalar_default(ty).map(str::to_string)
            }
            _ => None,
        }
    }

    fn origin(&self, expr: &Expr<'_>) -> Option<usize> {
        self.origins.get(&self.place_root(expr)?).copied()
    }

    // Expanded macros can have distinct bindings with identical spelling.
    // Use the resolved binding id for both declarations and their uses.
    pub fn wrap_prologue(&self, code: String) -> String {
        if self.prologues.is_empty() {
            return code;
        }
        let mut lines = self.prologues.clone();
        lines.push(code);
        block(&lines)
    }

    fn local_name(&self, key: hir::HirId) -> String {
        let mut name = self.tcx.hir_name(key).to_string();
        if let Some(first) = name.chars().next()
            && first.is_uppercase()
        {
            // Macro type parameters can become uppercase value bindings in
            // expansion. Blood reserves that shape for types, not locals.
            let rest = &name[first.len_utf8()..];
            name = first.to_lowercase().collect::<String>() + rest;
        }
        self.unique_local(format!("{name}_ba{}", key.local_id.as_u32()))
    }

    fn unique_local(&self, mut name: String) -> String {
        while self.program.functions[&self.key]
            .params
            .iter()
            .any(|(p, _)| *p == name)
        {
            name.push('_');
        }
        name
    }

    // Structurally evaluate a condition built only from boolean literals and
    // short-circuit operators. Any operand that Rust would evaluate stays
    // unknown, so folding never discards an effect.
    fn const_bool(&self, e: &Expr<'tcx>) -> Option<bool> {
        match e.kind {
            E::Lit(lit) => match lit.node {
                LitKind::Bool(value) => Some(value),
                _ => None,
            },
            E::Binary(op, x, y) => {
                let left = self.const_bool(x)?;
                match op.node.as_str() {
                    "&&" if !left => Some(false),
                    "||" if left => Some(true),
                    "&&" | "||" => self.const_bool(y),
                    _ => None,
                }
            }
            E::Unary(UnOp::Not, x) => self.const_bool(x).map(|v| !v),
            E::DropTemps(x) | E::Use(x, _) => self.const_bool(x),
            _ => None,
        }
    }

    fn assignment_writebacks(&self, place: &'tcx Expr<'tcx>) -> Vec<String> {
        self.writebacks
            .iter()
            .filter(|writeback| {
                let mut scan = KeyUseScan {
                    check: &self.check,
                    key: writeback.key,
                    found: false,
                };
                <KeyUseScan as intravisit::Visitor>::visit_expr(&mut scan, place);
                scan.found
            })
            .map(|writeback| writeback.store.clone())
            .collect()
    }

    // `Option::as_mut` produces a temporary mutable reference that Blood has
    // no value for. For a primitive payload the exact local form is a copy
    // plus a writeback: the original enum is reconstructed before every
    // return and when the arm ends. Reads of the original inside the arm are
    // rejected, so the copy cannot become observably stale.
    fn option_as_mut_writeback(
        &mut self,
        cond: &'tcx Expr<'tcx>,
        yes: &'tcx Expr<'tcx>,
        no: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let E::Let(local) = cond.kind else {
            return Ok(None);
        };
        let E::MethodCall(_, receiver, [], _) = local.init.kind else {
            return Ok(None);
        };
        let Some(method) = self.check.type_dependent_def_id(local.init.hir_id) else {
            return Ok(None);
        };
        if self.tcx.item_name(method).as_str() != "as_mut" {
            return Ok(None);
        }
        if method.is_local() || self.tcx.trait_of_assoc(method).is_some() {
            return Err("unsupported Option::as_mut".into());
        }
        let Some(method_impl) = self.tcx.impl_of_assoc(method) else {
            return Err("unsupported Option::as_mut".into());
        };
        let impl_ty = self
            .tcx
            .type_of(method_impl)
            .instantiate_identity()
            .skip_normalization();
        if !matches!(impl_ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option))
        {
            return Err("unsupported Option::as_mut".into());
        }

        let PatKind::TupleStruct(ref path, [inner], dots) = local.pat.kind else {
            return Err("Option::as_mut pattern".into());
        };
        if dots.as_opt_usize().is_some() {
            return Err("Option::as_mut pattern".into());
        }
        let ctor = self
            .check
            .qpath_res(path, local.pat.hir_id)
            .opt_def_id()
            .ok_or("Option::as_mut pattern constructor")?;
        if !self
            .tcx
            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::OptionSome)
        {
            return Err("Option::as_mut non-Some pattern".into());
        }
        let PatKind::Binding(hir::BindingMode::NONE, key, _, None) = inner.kind else {
            return Err("Option::as_mut binding".into());
        };

        let ty::Adt(out_def, out_args) = self.check.expr_ty(local.init).kind() else {
            return Err("Option::as_mut output".into());
        };
        if !self
            .tcx
            .is_lang_item(out_def.did(), crate::LangItem::Option)
        {
            return Err("Option::as_mut output".into());
        }
        let ty::Ref(_, payload, hir::Mutability::Mut) = out_args.type_at(0).kind() else {
            return Err("Option::as_mut payload".into());
        };
        let payload = *payload;
        if !payload.is_primitive() || wide_int(payload) {
            return Err("non-scalar Option::as_mut payload".into());
        }
        let receiver_option = self.check.expr_ty(receiver).peel_refs();
        let ty::Adt(receiver_def, receiver_args) = receiver_option.kind() else {
            return Err("Option::as_mut receiver".into());
        };
        if !self
            .tcx
            .is_lang_item(receiver_def.did(), crate::LangItem::Option)
            || receiver_args.type_at(0) != payload
        {
            return Err("Option::as_mut receiver type".into());
        }
        let mut setup = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut setup)? else {
            return Err("Option::as_mut receiver place".into());
        };
        if !setup.is_empty() {
            return Err("computed Option::as_mut receiver".into());
        }
        let Some(root) = self.place_root(receiver) else {
            return Err("Option::as_mut receiver root".into());
        };

        let mut scan = OptionAsMutScan {
            check: &self.check,
            key,
            root,
            allowed: HashSet::new(),
            methods: Vec::new(),
            violation: false,
        };
        intravisit::walk_expr(&mut scan, yes);
        if scan.violation
            || !scan
                .methods
                .iter()
                .all(|id| self.integer_impl(*id).is_some())
        {
            return Err("unsafe Option::as_mut alias use".into());
        }

        let serial = local.init.hir_id.local_id.as_u32();
        let source = self.unique_local(format!("baAsMSrc{serial}"));
        let copy = self.unique_local(format!("baAsMCopy{serial}"));
        let enum_ty = self.ty(receiver_option)?;
        let payload_ty = self.ty(payload)?;
        let store = format!("{place} = {enum_ty}.Some({copy})");
        let saved = self.bindings.insert(key, copy.clone());
        self.writebacks.push(ActiveWriteback {
            key,
            store: store.clone(),
        });
        let value_ty = self.check.expr_ty(yes);
        let lowered = if value_ty.is_unit() {
            self.expr(yes)
        } else {
            self.direct_value(yes)
        };
        self.writebacks.pop();
        match saved {
            Some(previous) => {
                self.bindings.insert(key, previous);
            }
            None => {
                self.bindings.remove(&key);
            }
        }
        let yes_code = lowered?;
        let mut lines = vec![format!("let {copy}: {payload_ty} = {source}")];
        if value_ty.is_unit() {
            lines.extend([yes_code, store]);
        } else if value_ty.is_never() {
            // Every exit already stored the copy.
            lines.push(yes_code);
        } else {
            let value = self.unique_local(format!("baAsMValue{serial}"));
            lines.extend([format!("let {value} = {yes_code}"), store, value]);
        }
        let arm = block(&lines);
        let none = no
            .map(|e| self.direct_value(e))
            .transpose()?
            .unwrap_or_else(|| "()".into());
        Ok(Some(format!(
            "match {place} {{ .Some({source}) => {arm}, .None => {none} }}"
        )))
    }

    // assert_eq! and assert_ne! expand to a match on a tuple of two shared
    // references whose single arm panics through core::panicking::
    // panic_assert_failed when the comparison fails. Blood cannot represent
    // the reference tuple or the AssertKind payload, but the whole shape is
    // exactly `assert (left == right)` — or `!=` — because the panic
    // diverges and the payload values are effect-free borrows. Operands are
    // evaluated once each in tuple order, matching the macro. A non-
    // primitive operand could use a diverging user PartialEq, and any other
    // deviation from the shape is not an assertion.
    fn assert_macro_comparison(
        &mut self,
        head: &'tcx Expr<'tcx>,
        arms: &'tcx [hir::Arm<'tcx>],
    ) -> Result<Option<String>, String> {
        let miss = Ok(None);
        let [arm] = arms else {
            return miss;
        };
        if arm.guard.is_some() {
            return miss;
        }
        let E::Tup(pair) = head.kind else {
            return miss;
        };
        let [left_ref, right_ref] = pair else {
            return miss;
        };
        let (E::AddrOf(_, hir::Mutability::Not, left), E::AddrOf(_, hir::Mutability::Not, right)) =
            (left_ref.kind, right_ref.kind)
        else {
            return miss;
        };
        let PatKind::Tuple(pats, _) = arm.pat.kind else {
            return miss;
        };
        let [pl, pr] = pats else {
            return miss;
        };
        let (
            PatKind::Binding(hir::BindingMode::NONE, kl, _, None),
            PatKind::Binding(hir::BindingMode::NONE, kr, _, None),
        ) = (pl.kind, pr.kind)
        else {
            return miss;
        };
        let body = match arm.body.kind {
            E::Block(block, None) => {
                if let Some(tail) = block.expr {
                    if !block.stmts.is_empty() {
                        return miss;
                    }
                    tail
                } else if let [only] = block.stmts {
                    match only.kind {
                        StmtKind::Expr(e) | StmtKind::Semi(e) => e,
                        _ => return miss,
                    }
                } else {
                    return miss;
                }
            }
            _ => arm.body,
        };
        let E::If(cond, then, None) = body.kind else {
            return miss;
        };
        // assert_eq panics on `!(l == r)`, assert_ne on `l == r` or
        // `!(l != r)` depending on the macro version. The assertion is the
        // negation of the panic condition either way.
        let (cmp, invert) = match cond.kind {
            E::Unary(UnOp::Not, inner) => (inner, false),
            _ => (cond, true),
        };
        let E::Binary(op, bl, br) = cmp.kind else {
            return miss;
        };
        let operator = match (op.node, invert) {
            (hir::BinOpKind::Eq, false) | (hir::BinOpKind::Ne, true) => "==",
            (hir::BinOpKind::Ne, false) | (hir::BinOpKind::Eq, true) => "!=",
            _ => return miss,
        };
        let deref_of = |e: &'tcx Expr<'tcx>, key: hir::HirId| {
            let E::Unary(UnOp::Deref, inner) = e.kind else {
                return false;
            };
            let E::Path(ref path) = inner.kind else {
                return false;
            };
            matches!(
                self.check.qpath_res(path, inner.hir_id),
                Res::Local(id) if id == key
            )
        };
        if !((deref_of(bl, kl) && deref_of(br, kr)) || (deref_of(bl, kr) && deref_of(br, kl))) {
            return miss;
        }
        let mut scan = PanicAssertScan {
            tcx: self.tcx,
            check: &self.check,
            found: false,
        };
        intravisit::walk_expr(&mut scan, then);
        if !scan.found {
            return miss;
        }
        for operand in [left, right] {
            let ty = self.check.expr_ty_adjusted(operand);
            if !ty.is_primitive() && !ty.is_str() {
                return miss;
            }
        }
        Ok(Some(format!(
            "{{ assert ({} {} {}) }}",
            self.direct_value(left)?,
            operator,
            self.direct_value(right)?
        )))
    }

    // A ref mut binding on a local enum matched by value cannot write
    // through in Blood, because the payload is copied. The exact rewrite is
    // a functional reconstruction: copy the payload, run the arm against the
    // copy, then assign the enum back with the final payload. It applies
    // only when the binding never escapes the arm undereferenced, the
    // scrutinee is never read inside the arm, and the arm cannot exit early.

    // Display::fmt writes into an append-only memory buffer that can never
    // fail. The exact translation is a function returning the written text:
    // writes become pushes onto a local buffer in evaluation order, and the
    // final buffer is the result. A Display implementation that can return
    // Err does not fit this model, so any non-append use of the formatter or
    // Result stays unsupported rather than mistranslated.
    pub fn fmt_root(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        let mut formatter = None;
        for param in body.params {
            let ty = self.check.pat_ty(param.pat);
            if matches!(
                ty.peel_refs().kind(),
                ty::Adt(def, _) if matches!(
                    self.tcx.def_path_str(def.did()).as_str(),
                    "core::fmt::Formatter" | "std::fmt::Formatter"
                )
            ) && let PatKind::Binding(_, key, _, None) = param.pat.kind
            {
                formatter = Some(key);
            }
        }
        let Some(key) = formatter else {
            return Err("fmt without formatter".into());
        };
        let buf = self.unique_local(format!("baFmtText{}", e.hir_id.local_id.as_u32()));
        self.fmt_target = Some((key, buf.clone()));
        let E::Block(b, None) = e.kind else {
            return Err("fmt body shape".into());
        };
        let mut lines = vec![format!("let {buf} = \"\".clone()")];
        lines.extend(self.statement_lines(b)?);
        if let Some(tail) = b.expr {
            self.fmt_tail(tail, &mut lines)?;
        }
        lines.push(buf);
        Ok(block(&lines))
    }

    fn fmt_tail(&mut self, tail: &'tcx Expr<'tcx>, lines: &mut Vec<String>) -> Result<(), String> {
        // The tail is either a write, a nested fmt forward, control flow over
        // those, or the final `Ok(())`. Everything evaluates for its pushes
        // only; the written text is the buffer.
        if self.fmt_ok_unit(tail) {
            return Ok(());
        }
        let value = self.expr(tail)?;
        lines.push(value);
        Ok(())
    }

    fn fmt_ok_unit(&self, e: &Expr<'tcx>) -> bool {
        let E::Call(fun, [value]) = e.kind else {
            return false;
        };
        if !matches!(value.kind, E::Tup([])) {
            return false;
        }
        let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() else {
            return false;
        };
        self.tcx
            .is_lang_item(self.tcx.parent(id), crate::LangItem::ResultOk)
            || self.tcx.is_lang_item(id, crate::LangItem::ResultOk)
    }

    // Is this expression a use of the formatter parameter?
    fn fmt_param_use(&self, e: &Expr<'tcx>) -> bool {
        let Some((key, _)) = self.fmt_target else {
            return false;
        };
        match e.kind {
            E::Path(ref path) => matches!(
                self.check.qpath_res(path, e.hir_id),
                Res::Local(id) if id == key
            ),
            E::DropTemps(inner) | E::Use(inner, _) => self.fmt_param_use(inner),
            E::Unary(UnOp::Deref, inner) => self.fmt_param_use(inner),
            E::AddrOf(_, _, inner) => self.fmt_param_use(inner),
            _ => false,
        }
    }

    fn fmt_buffer(&self) -> Option<String> {
        self.fmt_target.as_ref().map(|(_, buf)| buf.clone())
    }

    // Decode the format template bytecode rustc emits for format_args!:
    // length-prefixed literal chunks (lengths 1..=191), holes as byte 192 in
    // argument order, terminated by 0. Anything else — explicit indices,
    // width or precision spec bytes — is not a simple template.
    fn fmt_template(bytes: &[u8]) -> Option<Vec<Option<String>>> {
        let mut tokens = Vec::new();
        let mut at = 0;
        while at < bytes.len() {
            let byte = bytes[at];
            if byte == 0 {
                return if at == bytes.len() - 1 {
                    Some(tokens)
                } else {
                    None
                };
            }
            if byte == 192 {
                tokens.push(None);
                at += 1;
                continue;
            }
            if byte > 191 {
                return None;
            }
            let len = byte as usize;
            at += 1;
            if at + len > bytes.len() {
                return None;
            }
            let piece = std::str::from_utf8(&bytes[at..at + len]).ok()?;
            tokens.push(Some(piece.to_string()));
            at += len;
        }
        None
    }

    fn fmt_escape(text: &str) -> String {
        let mut out = String::new();
        for c in text.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '$' => out.push_str("$$"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 || c as u32 == 0x7f => {
                    out.push_str(&format!("\\u{{{:x}}}", c as u32))
                }
                _ => out.push(c),
            }
        }
        out
    }

    // Parse the compiler-generated argument of write_fmt: a block ending in
    // format_arguments::new(template, &args) where args is an array of
    // format_argument::new_display(&x) calls. Returns the template tokens
    // and the argument expressions in order. Any other shape — width,
    // precision, Debug, hex — is not a simple write.
    fn fmt_parse_write(
        &self,
        e: &'tcx Expr<'tcx>,
    ) -> Option<(Vec<Result<String, usize>>, Vec<&'tcx Expr<'tcx>>)> {
        struct Scan<'a, 'tcx> {
            check: &'a Checked<'tcx>,
            tcx: TyCtxt<'tcx>,
            template: Option<Vec<u8>>,
            args: Vec<&'tcx Expr<'tcx>>,
            tuple: Vec<&'tcx Expr<'tcx>>,
            strs: Vec<String>,
            bad: bool,
        }
        impl<'tcx> intravisit::Visitor<'tcx> for Scan<'_, 'tcx> {
            fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
                match e.kind {
                    E::Lit(lit) if let LitKind::ByteStr(ref bytes, ..) = lit.node => {
                        if self.template.is_some() {
                            self.bad = true;
                        }
                        self.template = Some(bytes.as_byte_str().to_vec());
                    }
                    E::Lit(lit) if let LitKind::Str(sym, ..) = lit.node => {
                        self.strs.push(sym.as_str().to_string());
                    }
                    E::Tup(items)
                        if !items.is_empty()
                            && items.iter().all(|item| matches!(item.kind, E::AddrOf(..))) =>
                    {
                        for item in items {
                            let E::AddrOf(_, _, inner) = item.kind else {
                                unreachable!()
                            };
                            self.tuple.push(inner);
                        }
                    }
                    E::Call(fun, args) => {
                        if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind() {
                            let path = self.tcx.def_path_str(id);
                            if path.contains("fmt::rt::Argument") {
                                let name = self.tcx.item_name(id);
                                if name.as_str() != "new_display" {
                                    self.bad = true;
                                } else if let [arg] = args {
                                    self.args.push(arg);
                                }
                            }
                        }
                    }
                    _ => (),
                }
                intravisit::walk_expr(self, e);
            }
        }
        let mut scan = Scan {
            check: &self.check,
            tcx: self.tcx,
            template: None,
            args: Vec::new(),
            tuple: Vec::new(),
            strs: Vec::new(),
            bad: false,
        };
        intravisit::walk_expr(&mut scan, e);
        if scan.bad {
            return None;
        }
        let template = match scan.template.as_deref() {
            Some(bytes) => Self::fmt_template(bytes)?,
            // A hole-free template is a single literal: `Arguments::from_str`.
            None if scan.args.is_empty() => match scan.strs.as_slice() {
                [] => vec![],
                [piece] => vec![Some(piece.clone())],
                _ => return None,
            },
            None => return None,
        };
        let holes = template.iter().filter(|t| t.is_none()).count();
        if holes != scan.args.len() {
            return None;
        }
        // The macro borrows operands inline, or stores them in a tuple and
        // reads its fields. The tuple keeps evaluation order, while the reads
        // follow the holes: "{1}{0}" reads the second operand first.
        let (order, operands) = if scan
            .args
            .iter()
            .all(|arg| matches!(arg.kind, E::AddrOf(..)))
        {
            let operands = scan
                .args
                .iter()
                .map(|arg| match arg.kind {
                    E::AddrOf(_, _, inner) => inner,
                    _ => unreachable!(),
                })
                .collect::<Vec<_>>();
            ((0..operands.len()).collect::<Vec<_>>(), operands)
        } else {
            let order = scan
                .args
                .iter()
                .map(|arg| match arg.kind {
                    E::Field(_, name) => name.as_str().parse().ok(),
                    _ => None,
                })
                .collect::<Option<Vec<usize>>>()?;
            if scan.tuple.len() != order.len() || order.iter().any(|at| *at >= order.len()) {
                return None;
            }
            (order, scan.tuple)
        };
        let mut holes = order.into_iter();
        let tokens = template
            .into_iter()
            .map(|token| match token {
                Some(piece) => Some(Ok(piece)),
                None => holes.next().map(Err),
            })
            .collect::<Option<Vec<_>>>()?;
        Some((tokens, operands))
    }

    // Render one simple `{}` argument: text passes through, integers use the
    // decimal push primitives (byte-identical to Rust for every value), bool
    // branches. Anything else — floats, char, hex — is not simple.
    fn fmt_emit(
        &mut self,
        buf: &str,
        tokens: &[Result<String, usize>],
        values: Vec<&'tcx Expr<'tcx>>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        // Rust evaluates every argument once, in order, before any literal is
        // written. Bind them upfront so interleaving with the pushes cannot
        // reorder side effects.
        let mut bound = Vec::new();
        for (index, value) in values.into_iter().enumerate() {
            let ty = self.check.expr_ty_adjusted(value).peel_refs();
            let simple = Self::fmt_repeatable(value);
            let text = if simple {
                self.expr(value)?
            } else {
                let name = self.unique_local(format!("baFmtArg{index}"));
                let init = self.expr(value)?;
                lines.push(format!("let {name} = {init}"));
                name
            };
            bound.push((ty, text, value));
        }
        for token in tokens {
            match token {
                Ok(piece) => {
                    if piece.is_empty() {
                        continue;
                    }
                    lines.push(format!("{buf}.push(\"{}\")", Self::fmt_escape(piece)))
                }
                Err(at) => {
                    let (ty, text, arg) = bound.get(*at).ok_or("fmt hole count")?;
                    self.fmt_push_typed(buf, *ty, text.clone(), arg, lines)?;
                }
            }
        }
        Ok(())
    }

    fn fmt_repeatable(e: &Expr<'_>) -> bool {
        match e.kind {
            E::Path(_) => true,
            E::Field(base, _) => matches!(base.kind, E::Path(_)),
            _ => false,
        }
    }

    fn fmt_push_typed(
        &mut self,
        buf: &str,
        ty: ty::Ty<'tcx>,
        value: String,
        arg: &'tcx Expr<'tcx>,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        if ty.is_str()
            || matches!(ty.kind(), ty::Adt(def, _) if self.tcx.is_lang_item(def.did(), crate::LangItem::String))
        {
            lines.push(format!("{buf}.push({value})"));
            return Ok(());
        }
        if ty.is_bool() {
            lines.push(format!(
                "if {value} {{ {buf}.push(\"true\") }} else {{ {buf}.push(\"false\") }}"
            ));
            return Ok(());
        }
        match ty.kind() {
            ty::Uint(k) if !matches!(k, rustc_middle::ty::UintTy::U128) => {
                let conv = if matches!(
                    *k,
                    rustc_middle::ty::UintTy::U64 | rustc_middle::ty::UintTy::Usize
                ) {
                    value
                } else {
                    format!("({value}).to_u64()")
                };
                lines.push(format!("std.text.push_u64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Int(k) if !matches!(k, rustc_middle::ty::IntTy::I128) => {
                let conv = if matches!(
                    *k,
                    rustc_middle::ty::IntTy::I64 | rustc_middle::ty::IntTy::Isize
                ) {
                    value
                } else {
                    format!("({value}).to_i64()")
                };
                lines.push(format!("std.text.push_i64(mut {buf}, {conv})"));
                Ok(())
            }
            ty::Char => {
                lines.push(format!(
                    "std.text.push_char(mut {buf}, std.text.Char({value}))"
                ));
                Ok(())
            }
            ty::Adt(..) => {
                // A local type with a translated Display: the format hole
                // produces exactly its Display text.
                let text = self.fmt_display_text(arg, value)?;
                lines.push(format!("{buf}.push({text})"));
                Ok(())
            }
            _ => Err("fmt argument type".into()),
        }
    }

    fn fmt_display_text(&mut self, arg: &'tcx Expr<'tcx>, value: String) -> Result<String, String> {
        let tcx = self.tcx;
        let tr = tcx.get_diagnostic_item(sym::Display).ok_or("no Display")?;
        let fmt = tcx
            .associated_items(tr)
            .in_definition_order()
            .find(|item| item.name().as_str() == "fmt")
            .ok_or("no fmt")?;
        let env = ty::TypingEnv::post_analysis(tcx, self.id);
        let recv = self.check.expr_ty_adjusted(arg).peel_refs();
        if recv.is_ref() || recv.is_primitive() {
            return Err("fmt display type".into());
        }
        let targs = tcx.mk_args(&[recv.into()]);
        let instance = ty::Instance::try_resolve(tcx, env, fmt.def_id, targs)
            .ok()
            .flatten()
            .ok_or("fmt display resolve")?;
        if !instance.def_id().is_local() {
            return Err("fmt display nonlocal".into());
        }
        let key = self.call_key(instance.def_id(), instance.args)?;
        if Self::fmt_repeatable(arg) {
            return self.invoke(key, &[arg], None);
        }
        // A complex operand is pre-bound by the caller: invoke would
        // re-evaluate it, so render the call directly. Display fmt bodies
        // take the receiver by value and mutate nothing else.
        let Some(function) = self.program.functions.get(&key) else {
            if key.args.is_some() && self.program.functions.contains_key(&Key::original(key.id)) {
                self.request = Some(key);
            }
            return Err(format!("call to {}", tcx.def_path_str(key.id)));
        };
        if !function.effects.mutable.is_empty() {
            return Err("fmt display effect".into());
        }
        self.calls.push(crate::program::Call {
            target: key,
            handles_error: false,
            origins: vec![self.origin(arg)],
        });
        let name = &function.name;
        Ok(format!("{name}({value})"))
    }

    fn refmut_writeback(
        &self,
        head: &'tcx Expr<'tcx>,
        arm: &'tcx hir::Arm<'tcx>,
    ) -> Option<Writeback> {
        if arm.guard.is_some() || self.check.expr_ty(head).is_ref() {
            return None;
        }
        let PatKind::TupleStruct(ref path, [inner], dots) = arm.pat.kind else {
            return None;
        };
        if dots.as_opt_usize().is_some() {
            return None;
        }
        let PatKind::Binding(hir::BindingMode::REF_MUT, key, _, None) = inner.kind else {
            return None;
        };
        let E::Path(ref head_path) = head.kind else {
            return None;
        };
        let Res::Local(scrut) = self.check.qpath_res(head_path, head.hir_id) else {
            return None;
        };
        let scrut_ty = self.check.expr_ty(head);
        let ty::Adt(adt, _) = scrut_ty.peel_refs().kind() else {
            return None;
        };
        if !adt.did().is_local() || !adt.is_enum() {
            return None;
        }
        let payload = self
            .check
            .instantiate(self.check.node_type(key))
            .peel_refs();
        if !payload.is_primitive() {
            return None;
        }
        let ctor = self.check.qpath_res(path, arm.pat.hir_id).opt_def_id()?;
        let variant_did = self.tcx.parent(ctor);
        if self.tcx.def_kind(variant_did) != hir::def::DefKind::Variant {
            return None;
        }
        let variant = ident(self.tcx.item_name(variant_did));
        let mut scan = WritebackScan {
            check: &self.check,
            key,
            scrut,
            uses: 0,
            derefs: 0,
            violation: false,
        };
        intravisit::walk_expr(&mut scan, arm.body);
        if scan.violation || scan.uses != scan.derefs {
            return None;
        }
        Some(Writeback {
            scrut,
            key,
            variant,
        })
    }

    fn plain_copy_data(&self, ty: Ty<'tcx>) -> bool {
        self.plain_copy_data_at(ty, 0)
    }

    fn plain_copy_data_at(&self, ty: Ty<'tcx>, depth: u32) -> bool {
        if depth > 8 {
            return false;
        }
        match ty.kind() {
            ty::Ref(_, inner, hir::Mutability::Not) => self.plain_copy_data_at(*inner, depth + 1),
            ty::Ref(..) => false,
            ty::Tuple(fields) => fields
                .iter()
                .all(|field| self.plain_copy_data_at(field, depth + 1)),
            // Copy alone also admits Option<&Cell<_>>, whose value would
            // lose its connection to the original cell in a Blood tuple.
            ty::Adt(def, args) if self.tcx.is_lang_item(def.did(), crate::LangItem::Option) => {
                self.plain_copy_data_at(args.type_at(0), depth + 1)
            }
            ty::Array(inner, _) | ty::Slice(inner) => self.plain_copy_data_at(*inner, depth + 1),
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                self.plain_copy_data_at(args.type_at(0), depth + 1)
            }
            // A local aggregate of plain fields duplicates bitwise without
            // observable aliasing, which is all destructuring a fresh tuple
            // does. Types with identity are unreachable: references are
            // rejected recursively above, interior mutability lives in
            // non-local types, and destructors or unions never lower here.
            ty::Adt(def, args)
                if def.did().is_local()
                    && !def.is_union()
                    && !def.has_dtor(self.tcx)
                    && args.len() as u32 <= 8 =>
            {
                def.all_fields().all(|field| {
                    let field_ty = self
                        .tcx
                        .type_of(field.did)
                        .instantiate(self.tcx, args)
                        .skip_normalization();
                    !field_ty.has_non_region_param() && self.plain_copy_data_at(field_ty, depth + 1)
                })
            }
            ty::Adt(def, _) => {
                Some(def.did()) == self.tcx.lang_items().ordering_enum()
                    || self.program.types.integer_range(ty)
            }
            _ => ty.is_primitive() || ty.is_str(),
        }
    }

    fn take_pattern_guards(&self) -> Vec<String> {
        std::mem::take(&mut *self.pattern_guards.borrow_mut())
    }

    // Rust struct/enum constant patterns use structural equality. Blood
    // guards can reproduce that exactly for Copy aggregates made only of
    // scalar fields by comparing each leaf field.
    fn structural_equality(
        &self,
        left: &str,
        ty: Ty<'tcx>,
        right: &str,
    ) -> Result<Vec<String>, String> {
        if wide_int(ty) {
            return Ok(vec![
                format!("({left}).0 == ({right}).0"),
                format!("({left}).1 == ({right}).1"),
            ]);
        }
        if ty.is_numeric() || ty.is_bool() || ty.is_char() {
            return Ok(vec![format!("{left} == {right}")]);
        }
        if let ty::Tuple(fields) = ty.kind() {
            let mut tests = Vec::new();
            for (index, field) in fields.iter().enumerate() {
                tests.extend(self.structural_equality(
                    &format!("({left}).{index}"),
                    field,
                    &format!("({right}).{index}"),
                )?);
            }
            return Ok(tests);
        }
        let ty::Adt(def, args) = ty.kind() else {
            return Err("constant pattern type".into());
        };
        if !def.did().is_local() || !def.is_struct() || def.has_dtor(self.tcx) {
            return Err("constant pattern type".into());
        }
        let mut tests = Vec::new();
        for field in def.all_fields() {
            let field_ty = self
                .tcx
                .type_of(field.did)
                .instantiate(self.tcx, args)
                .skip_normalization();
            let name = if field
                .name
                .as_str()
                .starts_with(|c: char| c.is_ascii_digit())
            {
                format!("field{}", field.name.as_str())
            } else {
                ident(field.name)
            };
            tests.extend(self.structural_equality(
                &format!("({left}).{name}"),
                field_ty,
                &format!("({right}).{name}"),
            )?);
        }
        Ok(tests)
    }

    fn irrefutable_tuple_pattern(&self, pat: &'tcx Pat<'tcx>) -> bool {
        match pat.kind {
            PatKind::Tuple(fields, rest) => {
                rest.as_opt_usize().is_none()
                    && fields
                        .iter()
                        .all(|field| self.irrefutable_tuple_pattern(field))
            }
            PatKind::Ref(inner, ..) => self.irrefutable_tuple_pattern(inner),
            PatKind::Binding(..) | PatKind::Wild => true,
            _ => false,
        }
    }

    fn tuple_binding(&mut self, pat: &'tcx Pat<'tcx>) -> Code {
        let ty = self.check.pat_ty(pat);
        if !self.plain_copy_data(ty) && !self.program.types.owned_text(ty) {
            return Err("non-scalar tuple binding".into());
        }
        match pat.kind {
            PatKind::Tuple(fields, rest) if fields.len() >= 2 && rest.as_opt_usize().is_none() => {
                let fields = fields
                    .iter()
                    .map(|field| self.tuple_binding(field))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            PatKind::Ref(inner, ..) => self.tuple_binding(inner),
            PatKind::Binding(hir::BindingMode::MUT, key, _, None)
                if !self.check.pat_ty(pat).is_ref() =>
            {
                Ok(self.local_name(key))
            }
            PatKind::Binding(hir::BindingMode::REF, key, _, None) => Ok(self.local_name(key)),
            PatKind::Binding(hir::BindingMode::NONE, ..) | PatKind::Wild => self.pattern(pat),
            _ => Err("tuple binding".into()),
        }
    }

    // Read each part of an irrefutable pattern from one evaluated value.
    fn bind_parts(
        &mut self,
        pat: &'tcx Pat<'tcx>,
        base: &str,
        lines: &mut Vec<String>,
    ) -> Result<(), String> {
        let ty = self.check.pat_ty(pat);
        match pat.kind {
            PatKind::Wild => Ok(()),
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None)
                if self.program.types.is_copy(ty) && !self.program.types.borrowed(ty) =>
            {
                let local = self.local_name(key);
                lines.push(format!("let {local}: {} = {base}", self.ty(ty)?));
                self.bindings.insert(key, local);
                Ok(())
            }
            PatKind::Slice(parts, None, []) if matches!(ty.kind(), ty::Array(..)) => {
                for (index, part) in parts.iter().enumerate() {
                    self.bind_parts(part, &format!("{base}[{index}]"), lines)?;
                }
                Ok(())
            }
            PatKind::Struct(_, fields, _)
                if ty
                    .ty_adt_def()
                    .is_some_and(|d| d.is_struct() && d.did().is_local()) =>
            {
                for field in fields {
                    self.bind_parts(field.pat, &format!("{base}.{}", ident(field.ident)), lines)?;
                }
                Ok(())
            }
            _ => Err("destructuring binding".into()),
        }
    }

    fn float_literal(&self, pat: &Pat<'_>) -> bool {
        matches!(pat.kind, PatKind::Expr(_)) && self.check.pat_ty(pat).is_floating_point()
    }

    fn slice_pattern_inner<'p>(&self, mut pat: &'p Pat<'tcx>) -> &'p Pat<'tcx> {
        while let PatKind::Ref(inner, ..) = pat.kind {
            pat = inner;
        }
        pat
    }

    fn is_slice_pattern(&self, pat: &'tcx Pat<'tcx>) -> bool {
        let inner = self.slice_pattern_inner(pat);
        matches!(inner.kind, PatKind::Slice(..))
            && matches!(self.check.pat_ty(inner).peel_refs().kind(), ty::Slice(_))
    }

    // Blood deliberately has no slice patterns. Compile the safe scalar
    // subset to a whole-value binding, a length/index guard, and arm-local
    // bindings. This preserves Rust's single scrutinee evaluation and the
    // fall-through behavior of a failed match.
    fn slice_pattern_plan(
        &mut self,
        pat: &'tcx Pat<'tcx>,
    ) -> Result<Option<(String, Vec<String>)>, String> {
        let inner = self.slice_pattern_inner(pat);
        let PatKind::Slice(parts, rest, suffix) = inner.kind else {
            return Ok(None);
        };
        if !suffix.is_empty() {
            return Err("slice suffix pattern".into());
        }
        let ty::Slice(element) = self.check.pat_ty(inner).peel_refs().kind() else {
            return Ok(None);
        };
        if wide_int(*element) || !(element.is_numeric() || element.is_bool() || element.is_char()) {
            return Err("non-scalar slice pattern".into());
        }
        let binder = self.unique_local(format!("baSlice{}", pat.hir_id.local_id.as_u32()));
        let fixed = parts.len();
        let mut tests = Vec::new();
        if rest.is_some() {
            tests.push(format!("{binder}.len() >= {fixed}"));
        } else {
            tests.push(format!("{binder}.len() == {fixed}"));
        }
        let mut prologue = Vec::new();
        for (index, part) in parts.iter().enumerate() {
            let access = format!("{binder}[{index}]");
            if matches!(part.kind, PatKind::Binding(..))
                && self.check.pat_ty(part).ref_mutability() == Some(hir::Mutability::Mut)
            {
                return Err("mutable slice pattern".into());
            }
            match part.kind {
                PatKind::Wild => (),
                PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::MUT, key, _, None) => {
                    let local = self.local_name(key);
                    prologue.push(format!("let {local}: {} = {access}", self.ty(*element)?));
                    self.bindings.insert(key, local);
                }
                PatKind::Expr(value) => {
                    let PatExprKind::Lit { ref lit, negated } = value.kind else {
                        return Err("slice pattern element".into());
                    };
                    let sign = if negated { "-" } else { "" };
                    tests.push(format!("{access} == {sign}{}", literal(lit)?));
                }
                PatKind::Or(alternatives) => {
                    let mut choices = Vec::new();
                    for choice in alternatives {
                        let PatKind::Expr(value) = choice.kind else {
                            return Err("slice pattern alternative".into());
                        };
                        let PatExprKind::Lit { ref lit, negated } = value.kind else {
                            return Err("slice pattern alternative".into());
                        };
                        let sign = if negated { "-" } else { "" };
                        choices.push(format!("{access} == {sign}{}", literal(lit)?));
                    }
                    tests.push(format!("({})", choices.join(" || ")));
                }
                _ => return Err("slice pattern element".into()),
            }
        }
        if let Some(rest) = rest {
            if matches!(rest.kind, PatKind::Binding(..))
                && self.check.pat_ty(rest).ref_mutability() != Some(hir::Mutability::Not)
            {
                return Err("mutable slice pattern".into());
            }
            match rest.kind {
                PatKind::Wild => (),
                PatKind::Binding(_, key, _, sub)
                    if sub.is_none_or(|sub| matches!(sub.kind, PatKind::Wild)) =>
                {
                    let local = self.local_name(key);
                    let mapped = self.program.types.signature_type(self.check.pat_ty(rest))?;
                    prologue.push(format!("let {local}: {mapped} = {binder}[{fixed}..]"));
                    self.bindings.insert(key, local);
                }
                _ => return Err("slice rest pattern".into()),
            }
        }
        let pattern = format!("{binder} if {}", tests.join(" && "));
        Ok(Some((pattern, prologue)))
    }

    fn prepend_prologue(prologue: Vec<String>, code: String) -> String {
        let mut lines = prologue;
        lines.push(code);
        block(&lines)
    }

    fn direct_with_prologue(&mut self, prologue: Vec<String>, body: &'tcx Expr<'tcx>) -> Code {
        let value = self.direct_value(body)?;
        Ok(Self::prepend_prologue(prologue, value))
    }

    fn arm_pattern(&mut self, pat: &'tcx Pat<'tcx>) -> Code {
        if self.float_literal(pat)
            && let PatKind::Expr(value) = pat.kind
            && let PatExprKind::Lit { ref lit, negated } = value.kind
        {
            // Blood has no float literal patterns. Rust compares them with ==.
            let name = self.unique_local(format!("baFloat{}", pat.hir_id.local_id.as_u32()));
            let sign = if negated { "-" } else { "" };
            return Ok(format!("{name} if {name} == {sign}{}", literal(lit)?));
        }
        if let PatKind::Slice(parts, None, []) = pat.kind
            && matches!(self.check.pat_ty(pat).kind(), ty::Array(..))
            && parts.iter().all(|part| {
                matches!(
                    part.kind,
                    PatKind::Expr(p) if matches!(p.kind, PatExprKind::Lit { .. })
                )
            })
            && !parts.is_empty()
        {
            // Blood has no array literal patterns. A guard comparing each
            // element in order is exact: match arms fall through when the
            // guard is false, and literal equality needs no binding.
            let name = self.unique_local(format!("baArray{}", pat.hir_id.local_id.as_u32()));
            let mut tests = Vec::new();
            for (index, part) in parts.iter().enumerate() {
                let PatKind::Expr(p) = part.kind else {
                    unreachable!()
                };
                let PatExprKind::Lit { ref lit, negated } = p.kind else {
                    unreachable!()
                };
                tests.push(format!(
                    "{name}[{index}] == {}{}",
                    if negated { "-" } else { "" },
                    literal(lit)?
                ));
            }
            return Ok(format!("{name} if {}", tests.join(" && ")));
        }
        let ranges = match pat.kind {
            PatKind::Range(..) => std::slice::from_ref(pat),
            PatKind::Or(parts) if parts.iter().any(|p| matches!(p.kind, PatKind::Range(..))) => {
                parts
            }
            _ => return self.pattern(pat),
        };
        let ty = self.check.pat_ty(pat);
        if !ty.is_integral() && !ty.is_char() {
            return Err("non-integral range pattern".into());
        }
        // Blood guards bind the already evaluated subject. Keep the original
        // bound so an inclusive maximum never requires adding one.
        let name = self.unique_local(format!("baRange{}", pat.hir_id.local_id.as_u32()));
        let bound = |bound: &hir::PatExpr<'_>| {
            let PatExprKind::Lit { ref lit, negated } = bound.kind else {
                return Err("non-literal range pattern".to_string());
            };
            Ok(format!(
                "{}{}",
                if negated { "-" } else { "" },
                literal(lit)?
            ))
        };
        let mut choices = Vec::new();
        for part in ranges {
            choices.push(match part.kind {
                PatKind::Expr(value) => format!("{name} == {}", bound(value)?),
                PatKind::Range(lo, hi, end) => {
                    let upper = match end {
                        hir::RangeEnd::Included => "<=",
                        hir::RangeEnd::Excluded => "<",
                    };
                    let mut tests = Vec::new();
                    for (limit, op) in [(lo, ">="), (hi, upper)] {
                        if let Some(limit) = limit {
                            tests.push(format!("{name} {op} {}", bound(limit)?));
                        }
                    }
                    tests.join(" && ")
                }
                _ => return Err("range alternative".into()),
            });
        }
        Ok(if let [only] = &choices[..] {
            format!("{name} if {only}")
        } else {
            format!("{name} if (({}))", choices.join(") || ("))
        })
    }

    fn pattern(&mut self, pat: &'tcx Pat<'tcx>) -> Code {
        match pat.kind {
            PatKind::Binding(hir::BindingMode::NONE | hir::BindingMode::REF, key, _, None) => {
                // Match ergonomics can bind a reference even without an
                // explicit ref modifier. Blood captures a separate value.
                let binding_ty = self.check.instantiate(self.check.node_type(key));
                if let ty::Ref(_, inner, mutability) = binding_ty.kind()
                    && (*mutability == hir::Mutability::Mut
                        || !inner
                            .is_freeze(self.tcx, ty::TypingEnv::post_analysis(self.tcx, self.id)))
                {
                    return Err("mutable pattern alias".into());
                }
                Ok(self.local_name(key))
            }
            PatKind::Wild => Ok("_".into()),
            PatKind::Ref(p, ..) => self.pattern(p),
            // An array of plain bindings always matches. Bind it whole and
            // read the elements from that copy.
            PatKind::Slice(parts, None, [])
                if let ty::Array(element, _) = self.check.pat_ty(pat).kind()
                    && scalar_default(*element).is_some()
                    && !wide_int(*element) =>
            {
                let name = self.unique_local(format!("baParts{}", pat.hir_id.local_id.as_u32()));
                for (index, part) in parts.iter().enumerate() {
                    match part.kind {
                        PatKind::Wild => (),
                        PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::REF,
                            key,
                            _,
                            None,
                        ) if !matches!(
                            self.check.instantiate(self.check.node_type(key)).kind(),
                            ty::Ref(_, _, hir::Mutability::Mut)
                        ) =>
                        {
                            self.bindings.insert(key, format!("{name}[{index}]"));
                        }
                        _ => return Err("pattern".into()),
                    }
                }
                Ok(name)
            }
            PatKind::Tuple(fields, rest)
                if fields.len() >= 2
                    && rest.as_opt_usize().is_none()
                    && self.plain_copy_data(self.check.pat_ty(pat)) =>
            {
                let fields = fields
                    .iter()
                    .map(|field| self.pattern(field))
                    .collect::<Result<Vec<_>, _>>()?;
                Ok(format!("({})", fields.join(", ")))
            }
            PatKind::Or(alternatives) => {
                let guards = self.pattern_guards.borrow().len();
                let mut arrays = false;
                pat.walk(|part| {
                    arrays |= matches!(part.kind, PatKind::Slice(..));
                    true
                });
                if arrays {
                    return Err("pattern".into());
                }
                let patterns = alternatives
                    .iter()
                    .map(|part| self.pattern(part))
                    .collect::<Result<Vec<_>, _>>()?;
                if self.pattern_guards.borrow().len() != guards {
                    return Err("constant alternative pattern".into());
                }
                Ok(patterns.join(" | "))
            }
            PatKind::TupleStruct(ref path, parts, dots) => {
                let id = self
                    .check
                    .qpath_res(path, pat.hir_id)
                    .opt_def_id()
                    .ok_or("pattern constructor")?;
                let parent = self.tcx.parent(id);
                let variant = self.tcx.item_name(parent);
                if !parent.is_local()
                    && let [inner] = parts
                {
                    return Ok(format!(".{variant}({})", self.pattern(inner)?));
                }
                if self.tcx.def_kind(parent) != hir::def::DefKind::Variant
                    || dots.as_opt_usize().is_some()
                    || parts.is_empty()
                {
                    return Err("tuple constructor pattern".into());
                }
                // Local tuple variants use named fields in the generated enum.
                let mut fields = Vec::new();
                for (index, part) in parts.iter().enumerate() {
                    fields.push(format!("field{index}: {}", self.pattern(part)?));
                }
                Ok(format!(".{} {{ {} }}", ident(variant), fields.join(", ")))
            }
            PatKind::Expr(p) => match p.kind {
                PatExprKind::Lit { ref lit, negated } => {
                    if wide_int(self.check.pat_ty(pat)) {
                        wide_pattern_literal(lit, negated)
                    } else {
                        Ok(format!(
                            "{}{}",
                            if negated { "-" } else { "" },
                            literal(lit)?
                        ))
                    }
                }
                PatExprKind::Path(ref path) => {
                    let id = self
                        .check
                        .qpath_res(path, p.hir_id)
                        .opt_def_id()
                        .ok_or("pattern path")?;
                    if matches!(self.tcx.def_kind(id), hir::def::DefKind::Ctor(..)) {
                        return Ok(format!(
                            ".{}",
                            ident(self.tcx.item_name(self.tcx.parent(id)))
                        ));
                    }
                    if !matches!(
                        self.tcx.def_kind(id),
                        hir::def::DefKind::Const | hir::def::DefKind::AssocConst
                    ) {
                        return Err("constant pattern".into());
                    }
                    let value = self.constant(self.resolve(id, p.hir_id))?;
                    let name =
                        self.unique_local(format!("baConst{}", pat.hir_id.local_id.as_u32()));
                    let tests = self.structural_equality(&name, self.check.pat_ty(pat), &value)?;
                    self.pattern_guards.borrow_mut().extend(tests);
                    Ok(name)
                }
            },
            PatKind::Struct(ref path, fields, rest) => {
                let id = self
                    .check
                    .qpath_res(path, pat.hir_id)
                    .opt_def_id()
                    .ok_or("pattern constructor")?;
                let kind = self.tcx.def_kind(id);
                let ctor = if kind == hir::def::DefKind::Variant {
                    format!(".{}", ident(self.tcx.item_name(id)))
                } else {
                    let parent = self.tcx.parent(id);
                    if self.tcx.def_kind(parent) == hir::def::DefKind::Variant {
                        format!(".{}", ident(self.tcx.item_name(parent)))
                    } else if matches!(
                        kind,
                        hir::def::DefKind::Struct | hir::def::DefKind::Ctor(..)
                    ) {
                        let owner = if kind == hir::def::DefKind::Struct {
                            id
                        } else {
                            parent
                        };
                        // Irrefutable plain struct destructuring is exact
                        // either way: the fields named here are the ones read.
                        self.program.types.name(owner)?
                    } else {
                        return Err("struct pattern outside a variant".into());
                    }
                };
                let mut parts = Vec::new();
                for field in fields {
                    if field
                        .ident
                        .as_str()
                        .starts_with(|c: char| c.is_ascii_digit())
                    {
                        return Err("tuple fields in a struct pattern".into());
                    }
                    parts.push(format!(
                        "{}: {}",
                        ident(field.ident),
                        self.pattern(field.pat)?
                    ));
                }
                if rest.is_some() {
                    parts.push("..".into());
                }
                Ok(format!("{ctor} {{ {} }}", parts.join(", ")))
            }
            // The unit type has exactly one value, so matching it against a
            // wildcard is exact rather than a lossy approximation.
            PatKind::Tuple(fields, ..) if fields.is_empty() => Ok("_".into()),
            _ => Err("pattern".into()),
        }
    }

    /// Rust runs the right side of an assignment before the operands of the
    /// place. Blood runs them in source order, which only matters when the
    /// right side can change what the place reads.
    fn assigns_value_first(&self, place: &'tcx Expr<'tcx>, value: &'tcx Expr<'tcx>) -> bool {
        let mut left = EffectScan::new(&self.check);
        intravisit::Visitor::visit_expr(&mut left, place);
        let mut right = EffectScan::new(&self.check);
        intravisit::Visitor::visit_expr(&mut right, value);
        left.computed
            && right.effects
            && (left.effects || right.closure || !left.locals.is_disjoint(&right.locals))
    }

    /// Whether nothing that could change a value runs in expr before it reads key.
    fn evaluates_first(&self, expr: &Expr<'_>, key: hir::HirId) -> bool {
        let first = |parts: Vec<&Expr<'_>>| {
            parts
                .into_iter()
                .find(|part| !matches!(part.kind, E::Lit(_)) && !self.other_local(part, key))
                .is_some_and(|part| self.evaluates_first(part, key))
        };
        match expr.kind {
            E::Path(ref path) => {
                matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(id) if id == key)
            }
            E::MethodCall(_, recv, args, _) => first(std::iter::once(recv).chain(args).collect()),
            E::Call(callee, args) => {
                matches!(callee.kind, E::Path(_)) && first(args.iter().collect())
            }
            E::Binary(_, x, y) => first(vec![x, y]),
            E::Tup(parts) => first(parts.iter().collect()),
            E::Unary(_, x)
            | E::Cast(x, _)
            | E::DropTemps(x)
            | E::AddrOf(_, _, x)
            | E::Field(x, _)
            | E::Match(x, ..)
            | E::If(x, ..) => self.evaluates_first(x, key),
            E::Let(binding) => self.evaluates_first(binding.init, key),
            _ => false,
        }
    }

    fn other_local(&self, expr: &Expr<'_>, key: hir::HirId) -> bool {
        matches!(expr.kind, E::Path(ref path)
            if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(id) if id != key))
    }

    // Exact pure single-instruction floating-point operations. Only direct
    // local places are accepted: a computed asm place would be evaluated once
    // in Rust but could be duplicated by a naive read-write expansion.
    fn pure_float_asm(
        &mut self,
        asm: &'tcx hir::InlineAsm<'tcx>,
    ) -> Result<Option<String>, String> {
        if !matches!(asm.asm_macro, AsmMacro::Asm) {
            return Ok(None);
        }
        let required = InlineAsmOptions::PURE | InlineAsmOptions::NOMEM | InlineAsmOptions::NOSTACK;
        if asm.options != required {
            return Ok(None);
        }
        let mut template = String::new();
        for piece in asm.template {
            match piece {
                InlineAsmTemplatePiece::String(text) => template.push_str(text),
                InlineAsmTemplatePiece::Placeholder {
                    operand_idx,
                    modifier,
                    ..
                } => match modifier {
                    Some(modifier) => template.push_str(&format!("{{{operand_idx}:{modifier}}}")),
                    None => template.push_str(&format!("{{{operand_idx}}}")),
                },
            }
        }
        let op = match template.as_str() {
            "sqrtss {0}, {0}" => ("sqrt", "xmm_reg", self.tcx.types.f32, 1),
            "sqrtsd {0}, {0}" => ("sqrt", "xmm_reg", self.tcx.types.f64, 1),
            "fsqrt {0:s}, {0:s}" => ("sqrt", "vreg", self.tcx.types.f32, 1),
            "fsqrt {0:d}, {0:d}" => ("sqrt", "vreg", self.tcx.types.f64, 1),
            "frintn {0:s}, {0:s}" => ("rint", "vreg", self.tcx.types.f32, 1),
            "frintn {0:d}, {0:d}" => ("rint", "vreg", self.tcx.types.f64, 1),
            "fmadd {0:s}, {0:s}, {1:s}, {2:s}" => ("fma", "vreg", self.tcx.types.f32, 3),
            "fmadd {0:d}, {0:d}, {1:d}, {2:d}" => ("fma", "vreg", self.tcx.types.f64, 3),
            _ => return Ok(None),
        };
        let (name, class, float, inputs) = op;
        let direct_local = |expr: &Expr<'tcx>| {
            matches!(expr.kind, E::Path(ref path)
                if matches!(self.check.qpath_res(path, expr.hir_id), Res::Local(_)))
        };
        let check_reg =
            |reg: &hir::InlineAsmRegOrRegClass| reg.reg_class().name().as_str() == class;
        let result = match (name, inputs, asm.operands) {
            (
                "sqrt",
                1,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg,
                            late: false,
                            expr,
                        },
                        _,
                    ),
                ],
            ) if check_reg(reg) && self.check.expr_ty(expr) == float && direct_local(expr) => {
                let place = self.expr(expr)?;
                format!("{place} = {place}.sqrt()")
            }
            (
                "rint",
                1,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg,
                            late: false,
                            expr,
                        },
                        _,
                    ),
                ],
            ) if check_reg(reg) && self.check.expr_ty(expr) == float && direct_local(expr) => {
                let place = self.expr(expr)?;
                format!("{place} = {place}.round_ties_even()")
            }
            (
                "fma",
                3,
                [
                    (
                        hir::InlineAsmOperand::InOut {
                            reg: xreg,
                            late: false,
                            expr: x,
                        },
                        _,
                    ),
                    (hir::InlineAsmOperand::In { reg: yreg, expr: y }, _),
                    (hir::InlineAsmOperand::In { reg: zreg, expr: z }, _),
                ],
            ) if check_reg(xreg)
                && check_reg(yreg)
                && check_reg(zreg)
                && self.check.expr_ty(x) == float
                && self.check.expr_ty(y) == float
                && self.check.expr_ty(z) == float
                && direct_local(x)
                && direct_local(y)
                && direct_local(z) =>
            {
                let x = self.expr(x)?;
                let y = self.expr(y)?;
                let z = self.expr(z)?;
                format!("{x} = {x}.fma({y}, {z})")
            }
            _ => return Ok(None),
        };
        Ok(Some(result))
    }

    fn statement_lines(&mut self, b: &'tcx hir::Block<'tcx>) -> Result<Vec<String>, String> {
        // The unsafe keyword itself does not change evaluation. Operations that
        // require unsafe proof still have to lower through an exact or safely
        // refined form below; unknown raw memory, volatile and assembly forms
        // remain errors.
        let mut lines = Vec::new();
        let body = self.tcx.hir_body_owned_by(self.id.expect_local());
        if let E::Block(root, _) = body.value.kind
            && b.hir_id == root.hir_id
        {
            for (index, param) in body.params.iter().enumerate() {
                if matches!(param.pat.kind, PatKind::Tuple(..)) {
                    let pat = self.tuple_binding(param.pat)?;
                    let (name, ty) = &self.program.functions[&self.key].params[index];
                    lines.push(format!("let {pat}: {ty} = {name}"));
                }
                if let PatKind::Binding(hir::BindingMode::MUT, key, name, _) = param.pat.kind
                    && !self.check.pat_ty(param.pat).is_ref()
                {
                    let local = format!("baLocal{index}");
                    lines.push(format!("let {local} = {}", ident(name)));
                    self.bindings.insert(key, local);
                }
            }
        }
        for (statement_index, stmt) in b.stmts.iter().enumerate() {
            match stmt.kind {
                StmtKind::Let(local) => {
                    let ty = self.check.pat_ty(local.pat);
                    // assert_eq!/assert_ne! construct a panic-only AssertKind
                    // payload. The panic call is lowered to a trap without its
                    // diagnostic payload, so this binding is dead in Blood.
                    if ty.ty_adt_def().is_some_and(|def| {
                        self.tcx.def_path_str(def.did()) == "core::panicking::AssertKind"
                    }) {
                        continue;
                    }
                    if let Some(init) = local.init
                        && let E::Closure(closure) = init.kind
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && self.check.expr_ty(init) == ty
                        && self
                            .tcx
                            .closure_captures(closure.def_id)
                            .iter()
                            .all(|capture| {
                                // The shared borrow keeps these places unchanged
                                // until the last call, so each call can read them.
                                matches!(
                                    capture.info.capture_kind,
                                    ty::UpvarCapture::ByRef(ty::BorrowKind::Immutable)
                                )
                            })
                        && local.els.is_none()
                    {
                        self.local_closures.insert(key, init);
                        continue;
                    }
                    if let Some(init) = local.init
                        && local.els.is_none()
                        && self.byte_chunks(local.pat, init, &mut lines)?
                    {
                        continue;
                    }
                    if let Some(init) = local.init
                        && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                            local.pat.kind
                        && local.els.is_none()
                        && let E::MethodCall(_, _, _, _) = init.kind
                        && self
                            .check
                            .type_dependent_def_id(init.hir_id)
                            .is_some_and(|id| {
                                self.tcx.trait_of_assoc(id).is_some_and(|tr| {
                                    self.tcx.is_lang_item(tr, crate::LangItem::Iterator)
                                }) && matches!(
                                    self.tcx.item_name(id).as_str(),
                                    "map"
                                        | "filter"
                                        | "copied"
                                        | "cloned"
                                        | "enumerate"
                                        | "zip"
                                        | "rev"
                                        | "scan"
                                        | "skip"
                                        | "take"
                                        | "step_by"
                                        | "chain"
                                        | "filter_map"
                                        | "flatten"
                                )
                            })
                        && match b.stmts.get(statement_index + 1).map(|next| next.kind) {
                            Some(StmtKind::Let(next)) => next.init,
                            Some(StmtKind::Semi(next) | StmtKind::Expr(next)) => Some(next),
                            Some(StmtKind::Item(_)) => None,
                            None => b.expr,
                        }
                        .is_some_and(|next| self.evaluates_first(next, key))
                    {
                        self.lazy_iterators.insert(key, init);
                        continue;
                    }
                    if wide_int(ty)
                        && let Some(init) = local.init
                        && let PatKind::Binding(
                            hir::BindingMode::NONE | hir::BindingMode::MUT,
                            key,
                            _,
                            None,
                        ) = local.pat.kind
                        && local.els.is_none()
                        && self.check.expr_ty(init) == ty
                    {
                        let value = self.wide_value(init)?;
                        lines.push(format!(
                            "let {}: (u64, u64) = {value}",
                            self.local_name(key)
                        ));
                        continue;
                    }
                    if matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Mut)) {
                        // The borrow is exclusive while the name is in use, so
                        // the name can stand for the place itself.
                        if let Some(init) = local.init
                            && let PatKind::Binding(hir::BindingMode::NONE, key, _, None) =
                                local.pat.kind
                            && self.check.expr_ty(init) == ty
                            && let Some(place) = self.exclusive_place(init, &mut lines)?
                        {
                            if let Some(root) = self.place_root(init) {
                                self.aliases.insert(key, root);
                            }
                            self.bindings.insert(key, place);
                            continue;
                        }
                        return Err("local mutable reference alias".into());
                    }
                    if crate::types::shared_str(ty)
                        && let PatKind::Binding(hir::BindingMode::MUT, key, _, None) =
                            local.pat.kind
                        && let Some(init) = local.init
                        && local.els.is_none()
                    {
                        lines.push(format!(
                            "let {}: str = ({}).clone()",
                            self.local_name(key),
                            self.expr(init)?
                        ));
                        continue;
                    }
                    if ty.is_ref()
                        && matches!(local.pat.kind, PatKind::Binding(hir::BindingMode::MUT, ..))
                        && !crate::types::shared_str(ty)
                        && !crate::types::shared_slice(ty)
                    {
                        return Err("reassignable reference".into());
                    }
                    let value = if let Some(init) = local.init {
                        self.expr(init)?
                    } else {
                        if !matches!(local.pat.kind, PatKind::Binding(_, _, _, None)) {
                            return Err("uninitialized local".into());
                        }
                        match scalar_default(ty) {
                            Some(value) => value.into(),
                            None => match self.scalar_struct(ty, None) {
                                Ok(value) => value,
                                Err(error) => match self.plain_default(ty) {
                                    // rustc definite-initialization analysis
                                    // guarantees every read of this local is
                                    // dominated by an assignment, so the
                                    // placeholder is never observed.
                                    Some(value) => value,
                                    None => return Err(error),
                                },
                            },
                        }
                    };
                    // Reuse the original place for shared aliases, especially
                    // Cell and structs containing Cell. Copying loses writes.
                    if let Some(init) = local.init
                        && let PatKind::Binding(mode, key, _, None) = local.pat.kind
                        && (mode == hir::BindingMode::REF
                            || (matches!(mode, hir::BindingMode::NONE | hir::BindingMode::MUT)
                                && ty.is_ref()))
                        && local.els.is_none()
                    {
                        // A shared slice is already a Blood view, so keep its
                        // lender relationship instead of flattening it to a copy.
                        if crate::types::shared_slice(ty) {
                            let local_ty = self.program.types.signature_type(ty)?;
                            lines.push(format!(
                                "let {}: {local_ty} = {value}",
                                self.local_name(key)
                            ));
                            continue;
                        }
                        // A shared str cannot observe writes. Materialize the
                        // text once, even if the initializer calls a getter.
                        if crate::types::shared_str(ty) {
                            lines.push(format!(
                                "let {}: str = ({value}).clone()",
                                self.local_name(key)
                            ));
                            continue;
                        }
                        let place = match init.kind {
                            E::AddrOf(_, _, x) => x,
                            _ => init,
                        };
                        if !matches!(place.kind, E::Path(_)) {
                            let shared = matches!(ty.kind(), ty::Ref(_, _, hir::Mutability::Not));
                            let mut checks = Vec::new();
                            if !shared || !self.stable_place(place, &mut checks)? {
                                // The data cannot change while it is borrowed,
                                // so a copy reads the same values.
                                if shared && self.program.types.snapshot_ref(ty) {
                                    lines.push(format!(
                                        "let {}: {} = ({value}).clone()",
                                        self.local_name(key),
                                        self.ty(ty)?
                                    ));
                                    continue;
                                }
                                return Err("borrowed place alias".into());
                            }
                            lines.extend(checks);
                        }
                        let actual = self.check.expr_ty(init);
                        if let Some(tr) = dynamic(self.check.expr_ty_adjusted(init))
                            && dynamic(actual).is_none()
                        {
                            // The enum owns its payload. Only snapshot a shared
                            // borrow when a copy cannot detach writes to it.
                            let receiver = Self::trait_receiver(actual)?;
                            let env = ty::TypingEnv::post_analysis(self.tcx, self.id);
                            if !self.tcx.type_is_copy_modulo_regions(env, receiver) {
                                return Err("non-Copy local trait object coercion".into());
                            }
                            let object = self.trait_object(tr, receiver, &value)?;
                            lines.push(format!("let {} = {object}", self.local_name(key)));
                            continue;
                        }
                        if let Some(root) = self.place_root(init) {
                            self.aliases.insert(key, root);
                        }
                        self.bindings.insert(key, value);
                        continue;
                    }
                    if local.els.is_none()
                        && matches!(local.pat.kind, PatKind::Struct(..) | PatKind::Slice(..))
                    {
                        let base = self
                            .unique_local(format!("baParts{}", local.pat.hir_id.local_id.as_u32()));
                        lines.push(format!("let {base}: {} = {value}", self.ty(ty)?));
                        self.bind_parts(local.pat, &base, &mut lines)?;
                        continue;
                    }
                    let pat = match local.pat.kind {
                        PatKind::Tuple(..) if local.els.is_none() => {
                            self.tuple_binding(local.pat)?
                        }
                        PatKind::Binding(hir::BindingMode::MUT, key, _, None) => {
                            self.local_name(key)
                        }
                        PatKind::Or(_) => return Err("local alternative pattern".into()),
                        _ => self.pattern(local.pat)?,
                    };
                    if !self.take_pattern_guards().is_empty() {
                        return Err("local constant pattern".into());
                    }
                    let mut line = if let Some(else_block) = local.els {
                        format!("let {pat} = {value} else {}", self.statements(else_block)?)
                    } else {
                        let local_ty = self.program.types.signature_type(ty)?;
                        format!("let {pat}: {local_ty} = {value}")
                    };
                    if pat == "_" {
                        line = format!("let ignored{} = {value}", stmt.hir_id.local_id.as_u32());
                    }
                    lines.push(line);
                }
                StmtKind::Expr(x) | StmtKind::Semi(x) => {
                    let ty = self.check.expr_ty(x);
                    if result_parts(self.tcx, ty).is_some() {
                        return Err("discarded Result".into());
                    }
                    // A macro-selected architecture branch is often
                    // `if true { return arch(...) }`. After constant-folding
                    // the condition, the rest of the function is unreachable
                    // in Rust and must not impose unsupported fallback code.
                    let terminates = matches!(x.kind, E::If(cond, yes, _)
                        if literal_condition(cond) == Some(true) && definite_divergence(yes));
                    let value = self.expr(x)?;
                    if !ty.is_unit() && !ty.is_never() {
                        lines.push(format!(
                            "let ignored{} = {value}",
                            stmt.hir_id.local_id.as_u32()
                        ));
                    } else {
                        lines.push(value);
                    }
                    if terminates {
                        self.terminated_blocks.insert(b.hir_id);
                        break;
                    }
                }
                StmtKind::Item(_) => (),
            }
        }
        Ok(lines)
    }

    fn statements(&mut self, b: &'tcx hir::Block<'tcx>) -> Code {
        let mut lines = self.statement_lines(b)?;
        if let Some(tail) = b.expr
            && !self.terminated_blocks.contains(&b.hir_id)
        {
            if let E::Block(root, _) = self
                .tcx
                .hir_body_owned_by(self.id.expect_local())
                .value
                .kind
                && root.hir_id == b.hir_id
            {
                lines.push(self.return_value(tail)?);
            } else {
                lines.push(self.direct_value(tail)?);
            }
        }
        if !self.lazy_iterators.is_empty() {
            return Err("unused lazy iterator".into());
        }
        Ok(block(&lines))
    }

    fn return_value(&mut self, expr: &'tcx Expr<'tcx>) -> Code {
        let result = self.direct_value(expr)?;
        let option_none = if let E::Path(ref path) = expr.kind {
            matches!(
                self.check.qpath_res(path, expr.hir_id),
                Res::Def(hir::def::DefKind::Ctor(..), id)
                    if self.tcx.is_lang_item(self.tcx.parent(id), crate::LangItem::OptionNone)
            )
        } else {
            false
        };
        if self.program.functions[&self.key].snapshot_text
            && !self.check.expr_ty(expr).is_never()
            && !option_none
        {
            return Ok(format!("({result}).clone()"));
        }
        Ok(result)
    }

    fn path(&self, e: &Expr<'_>, path: &hir::QPath<'_>) -> Code {
        match self.check.qpath_res(path, e.hir_id) {
            Res::Local(id) if self.local_closures.contains_key(&id) => {
                Err("escaping closure".into())
            }
            Res::Local(id) => Ok(self
                .bindings
                .get(&id)
                .cloned()
                .unwrap_or_else(|| self.local_name(id))),
            Res::Def(hir::def::DefKind::Ctor(..), id) => {
                if self.check.expr_ty(e).is_phantom_data() {
                    return Ok("()".into());
                }
                let parent = self.tcx.parent(id);
                let name = self.constructor_ty(self.check.expr_ty(e))?;
                if self.tcx.def_kind(parent) == hir::def::DefKind::Variant {
                    Ok(format!("{name}.{}", ident(self.tcx.item_name(parent))))
                } else {
                    Ok(format!("{name} {{}}"))
                }
            }
            Res::Def(hir::def::DefKind::AssocConst, id) if self.check.expr_ty(e).is_primitive() => {
                self.associated_scalar(id, e)
            }
            Res::Def(hir::def::DefKind::Const | hir::def::DefKind::AssocConst, id) => {
                self.constant(self.resolve(id, e.hir_id))
            }
            Res::Def(hir::def::DefKind::Static { .. }, id) => self.constant(id),
            Res::Def(hir::def::DefKind::ConstParam, id) => self.const_param(id),
            Res::Def(_, id) => Err(format!("value {}", self.tcx.def_path_str(id))),
            _ => Err("unresolved value".into()),
        }
    }

    // A read parameter in Blood is a view. Explicitly copy generic
    // aggregates before storing them or taking ownership of a match payload.
    fn value(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        let code = self.expr(e)?;
        if self
            .program
            .types
            .snapshot_ref(self.check.expr_ty_adjusted(e))
        {
            return Ok(format!("({code}).clone()"));
        }
        let ty = self.check.expr_ty(e);
        if let ty::Adt(def, args) = ty.kind()
            && def.did().is_local()
            && args.types().next().is_some()
            && self.program.types.is_copy(ty)
        {
            return Ok(format!("({code}).clone()"));
        }
        Ok(code)
    }

    fn plain_default(&self, ty: Ty<'tcx>) -> Option<String> {
        match ty.kind() {
            // Only composites peel: a reference to an array or tuple is
            // already value-erased everywhere in this translation model,
            // while a scalar reference can be a live view of a local, where
            // a detached copy would lose later writes.
            ty::Ref(_, inner, hir::Mutability::Not)
                if matches!(inner.kind(), ty::Array(..) | ty::Tuple(..)) =>
            {
                self.plain_default(*inner)
            }
            ty::Array(inner, len) => {
                let count = len.try_to_target_usize(self.tcx)?;
                if count == 0 || count > 64 {
                    return None;
                }
                let value = self.plain_default(*inner)?;
                Some(format!("[{}]", vec![value; count as usize].join(", ")))
            }
            ty::Tuple(fields) if !fields.is_empty() => {
                let parts = fields
                    .iter()
                    .map(|field| self.plain_default(field))
                    .collect::<Option<Vec<_>>>()?;
                Some(format!("({})", parts.join(", ")))
            }
            _ => scalar_default(ty).map(str::to_string),
        }
    }

    // A debug assertion can format an integer local without invoking user
    // code. Keep the failure condition, omitting the Rust diagnostic text.
    fn integer_debug_panic(&self, branch: &Expr<'tcx>) -> bool {
        let from_debug_assert = branch
            .span
            .macro_backtrace()
            .filter_map(|expansion| expansion.macro_def_id)
            .any(|id| {
                self.tcx
                    .is_diagnostic_item(rustc_span::sym::debug_assert_macro, id)
            });
        if !from_debug_assert {
            return false;
        }
        if let E::Block(outer, None) = branch.kind
            && outer.stmts.is_empty()
            && let Some(inner) = outer.expr
            && let E::Block(body, None) = inner.kind
            && body.expr.is_none()
            && let [stmt] = body.stmts
            && let StmtKind::Semi(call) = stmt.kind
            && let E::Call(fun, [message]) = call.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && self.tcx.is_lang_item(id, crate::LangItem::PanicFmt)
        {
            return self.formats_integer_local(message);
        }
        false
    }

    fn formats_integer_local(&self, message: &Expr<'tcx>) -> bool {
        // rustc expands format_args! into two lets. The first collects the
        // argument expressions, which must be safe to omit on the panic path.
        if let E::Block(args, None) = message.kind
            && let [inputs, _] = args.stmts
            && let StmtKind::Let(local) = inputs.kind
            && let Some(tuple) = local.init
            && let E::Tup([arg]) = tuple.kind
            && let E::AddrOf(_, _, val) = arg.kind
            && let E::Path(ref path) = val.kind
            && matches!(self.check.qpath_res(path, val.hir_id), Res::Local(_))
        {
            return self.check.expr_ty(val).is_integral();
        }
        false
    }

    fn scalar_conversion(&mut self, arg: &'tcx Expr<'tcx>, dest: Ty<'tcx>) -> Code {
        let source = self.check.expr_ty(arg);
        if wide_int(source) || wide_int(dest) {
            return self.wide_cast(arg, dest);
        }
        let target = self.ty(dest)?;
        let value = self.expr(arg)?;
        if source.is_bool() && dest.is_numeric() {
            let suffix = if dest.is_floating_point() {
                format!(".0{target}")
            } else {
                target
            };
            return Ok(format!("(if {value} {{ 1{suffix} }} else {{ 0{suffix} }})"));
        }
        let source = self.ty(source)?;
        if target == source {
            return Ok(value);
        }
        // A method receiver supplies no type context for e.g. -1 as u64.
        Ok(block(&[
            format!("let baCast: {source} = {value}"),
            format!("baCast.to_{target}()"),
        ]))
    }

    fn loop_jump(&self, dest: &hir::Destination) -> bool {
        if dest.label.is_none() {
            return true;
        }
        let Ok(target) = dest.target_id else {
            return false;
        };
        self.loop_labels.get(&target) == Some(&self.loop_depth)
    }

    fn labeled<T>(
        &mut self,
        id: hir::HirId,
        labeled: bool,
        f: impl FnOnce(&mut Self) -> Result<T, String>,
    ) -> Result<T, String> {
        self.loop_depth += 1;
        if labeled {
            self.loop_labels.insert(id, self.loop_depth);
        }
        let result = f(self);
        if labeled {
            self.loop_labels.remove(&id);
        }
        self.loop_depth -= 1;
        result
    }

    fn loop_block(&mut self, id: hir::HirId, labeled: bool, b: &'tcx hir::Block<'tcx>) -> Code {
        self.labeled(id, labeled, |this| this.statements(b))
    }

    fn loop_body(&mut self, id: hir::HirId, labeled: bool, body: &'tcx Expr<'tcx>) -> Code {
        self.labeled(id, labeled, |this| this.expr(body))
    }

    fn partial_range(&self, index: &'tcx Expr<'tcx>) -> bool {
        let ty::Adt(def, _) = self.check.expr_ty(index).kind() else {
            return false;
        };
        use crate::LangItem::{Range, RangeFrom, RangeTo, RangeToInclusive};
        [Range, RangeFrom, RangeTo, RangeToInclusive]
            .iter()
            .any(|&item| self.tcx.is_lang_item(def.did(), item))
    }

    fn builtin_index(&self, base: &'tcx Expr<'tcx>, index: &'tcx Expr<'tcx>) -> bool {
        self.check.expr_ty(index) == self.tcx.types.usize
            && match self.check.expr_ty(base).peel_refs().kind() {
                ty::Slice(_) | ty::Array(..) => true,
                ty::Adt(def, _) => self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()),
                _ => false,
            }
    }

    pub(super) fn byte_text_view(
        &mut self,
        expr: &'tcx Expr<'tcx>,
    ) -> Result<Option<String>, String> {
        let E::MethodCall(_, receiver, [], _) = expr.kind else {
            return Ok(None);
        };
        let ty = self.check.expr_ty(receiver).peel_refs();
        let text = ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String));
        if !text
            || self
                .check
                .type_dependent_def_id(expr.hir_id)
                .is_none_or(|id| self.tcx.item_name(id).as_str() != "as_bytes")
        {
            return Ok(None);
        }
        let value = self.expr(expr)?;
        let name = self.unique_local(format!("baByteText{}", expr.hir_id.local_id.as_u32()));
        Ok(Some(block(&[format!("let {name}: [u8] = {value}"), name])))
    }

    fn contains_partial_slice(&self, expr: &'tcx Expr<'tcx>) -> bool {
        match expr.kind {
            E::Index(base, index, _) => {
                self.partial_range(index) || self.contains_partial_slice(base)
            }
            E::DropTemps(base)
            | E::Use(base, _)
            | E::AddrOf(_, _, base)
            | E::Unary(UnOp::Deref, base)
            | E::Field(base, _) => self.contains_partial_slice(base),
            _ => false,
        }
    }

    fn slice_bound(&mut self, bound: &'tcx Expr<'tcx>) -> Code {
        let value = self.expr(bound)?;
        if matches!(bound.kind, E::Lit(_) | E::Path(_)) {
            return Ok(value);
        }
        // Blood needs an explicit type for literals inside a bound's block.
        // Keep the binding inside the index so the base is evaluated first.
        let name = self.unique_local(format!("baBound{}", bound.hir_id.local_id.as_u32()));
        Ok(block(&[format!("let {name}: u64 = {value}"), name]))
    }

    fn partial_slice(&mut self, base: &'tcx Expr<'tcx>, index: &'tcx Expr<'tcx>) -> Code {
        let ty = self.check.expr_ty(base).peel_refs();
        let text = ty.is_str()
            || ty
                .ty_adt_def()
                .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::String));
        let element = match self.check.expr_ty(base).peel_refs().kind() {
            ty::Slice(element) | ty::Array(element, _) => *element,
            ty::Adt(def, args) if self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()) => {
                args.type_at(0)
            }
            _ if text => self.tcx.types.u8,
            _ => return Err("unsupported slice base".into()),
        };
        if !element.is_primitive() && !matches!(element.kind(), ty::Param(_)) {
            return Err("non-Copy slice element".into());
        }
        let E::Struct(_, fields, hir::StructTailExpr::None) = index.kind else {
            return Err("stored slice range".into());
        };
        let source = self.expr(base)?;
        let (start, end) = match fields {
            [] if self.range_full(index) => (String::new(), String::new()),
            [field] if field.ident.name.as_str() == "start" => {
                (self.slice_bound(field.expr)?, String::new())
            }
            [field] if field.ident.name.as_str() == "end" => {
                let end = self.slice_bound(field.expr)?;
                let end = if self.tcx.is_lang_item(
                    self.check.expr_ty(index).ty_adt_def().unwrap().did(),
                    crate::LangItem::RangeToInclusive,
                ) {
                    format!("({end}) + 1u64")
                } else {
                    end
                };
                (String::new(), end)
            }
            [first, last] if first.ident.name.as_str() == "start" => {
                (self.slice_bound(first.expr)?, self.slice_bound(last.expr)?)
            }
            [first, last] if matches!(base.kind, E::Path(_)) => {
                // Range { end, start } evaluates end first. Only a plain
                // base can be delayed until after the endpoint expression.
                let name = self.unique_local(format!("baEnd{}", index.hir_id.local_id.as_u32()));
                let end = self.expr(first.expr)?;
                let start = self.slice_bound(last.expr)?;
                return Ok(block(&[
                    format!("let {name}: u64 = {end}"),
                    format!("{source}[{start}..{name}]"),
                ]));
            }
            _ => return Err("computed reversed slice base".into()),
        };
        Ok(format!("{source}[{start}..{end}]"))
    }

    pub fn expr(&mut self, e: &'tcx Expr<'tcx>) -> Code {
        let ty = self.check.expr_ty(e);
        if ty.is_box() && self.check.expr_ty_adjusted(e).is_box() {
            self.ty(self.check.expr_ty_adjusted(e))?;
        }
        if wide_int(ty)
            && !matches!(
                e.kind,
                E::Block(..)
                    | E::If(..)
                    | E::Match(..)
                    | E::Cast(..)
                    | E::Unary(UnOp::Deref, ..)
                    | E::DropTemps(..)
                    | E::AddrOf(..)
                    | E::Use(..)
            )
            && e.hir_id
                != self
                    .tcx
                    .hir_body_owned_by(self.id.expect_local())
                    .value
                    .hir_id
        {
            return Err(format!("unsupported width {ty} in expression"));
        }
        if crate::types::shared_str(self.check.expr_ty_adjusted(e))
            && !ty.is_never()
            && !ty.peel_refs().is_str()
            && !ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_lang_item(def.did(), crate::LangItem::String))
            && !self.program.types.shared_text(ty.peel_refs())
        {
            return Err("custom string coercion".into());
        }
        // The adjusted type can hide a user-defined Deref that selects a
        // different slice. Blood accepts Vec directly as a slice view.
        if self.check.expr_ty_adjusted(e).peel_refs().is_slice()
            && self.check.expr_adjustments(e).iter().any(|adjustment| {
                matches!(
                    adjustment.kind,
                    Adjust::Deref(DerefAdjustKind::Overloaded(_))
                )
            })
            && !ty
                .peel_refs()
                .ty_adt_def()
                .is_some_and(|def| self.tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
        {
            return Err("overloaded slice dereference".into());
        }
        if let Some((table, index)) = self.checked_slice_read(e) {
            let source = self.expr(table)?;
            let index = self.slice_bound(index)?;
            let ty = self.check.expr_ty(table);
            if ty.is_array() && !matches!(table.kind, E::Path(_)) {
                // A computed array needs an element type even inside a block.
                let name = self.unique_local(format!("baTable{}", e.hir_id.local_id.as_u32()));
                return Ok(block(&[
                    format!("let {name}: {} = {source}", self.ty(ty)?),
                    format!("{name}[{index}]"),
                ]));
            }
            return Ok(format!("({source})[{index}]"));
        }
        match e.kind {
            E::Block(b, None) => self.statements(b),
            E::Lit(ref lit) if ty.is_floating_point() => {
                Ok(format!("{}{}", literal(lit)?, self.ty(ty)?))
            }
            E::Lit(ref lit) => literal(lit),
            E::Path(ref path) => self.path(e, path),
            E::DropTemps(x) | E::AddrOf(_, _, x) | E::Use(x, _)
                if wide_int(self.check.expr_ty(x)) =>
            {
                self.wide_value(x)
            }
            E::DropTemps(x) | E::AddrOf(_, _, x) | E::Use(x, _) => self.expr(x),
            E::Unary(UnOp::Deref, x) if self.check.expr_ty(x).is_ref() => self.expr(x),
            E::Unary(UnOp::Deref, x) if self.check.expr_ty(x).is_box() => {
                self.ty(self.check.expr_ty(x))?;
                self.expr(x)
            }
            E::Unary(UnOp::Deref, _) => Err("overloaded dereference".into()),
            E::Unary(op, x) => {
                let op = if op == UnOp::Not && ty.is_integral() {
                    "~"
                } else {
                    op.as_str()
                };
                Ok(format!("({op}{})", self.expr(x)?))
            }
            E::Binary(op, x, y) => {
                let left = self.check.expr_ty(x);
                if matches!(op.node.as_str(), "==" | "!=")
                    && left == self.check.expr_ty(y)
                    && let Some(def) = left.ty_adt_def()
                    && def.is_enum()
                    && def.all_fields().next().is_none()
                    && !wide_int(def.repr().discr_type().to_ty(self.tcx))
                    && left.is_structural_eq_shallow(self.tcx)
                {
                    let lhs = self.enum_cast(x, self.tcx.types.u64)?;
                    let rhs = self.enum_cast(y, self.tcx.types.u64)?;
                    return Ok(format!("({lhs} {} {rhs})", op.node.as_str()));
                }
                if wide_int(left)
                    && op.node.is_comparison()
                    && left == self.check.expr_ty(y)
                    && self.check.type_dependent_def_id(e.hir_id).is_none()
                {
                    return self.wide_compare(x, y, op.node.as_str());
                }
                let ordered = op.node.is_comparison()
                    && left == self.check.expr_ty(y)
                    && matches!(left.peel_refs().kind(), ty::Param(p)
                        if self.program.functions[&self.key].ordered.contains(&p.index));
                // Blood compares optional scalars by value, as Rust does.
                let optional = matches!(op.node.as_str(), "==" | "!=")
                    && left == self.check.expr_ty(y)
                    && matches!(left.kind(), ty::Adt(def, args)
                        if self.tcx.is_lang_item(def.did(), crate::LangItem::Option)
                            && scalar_default(args.type_at(0)).is_some()
                            && !args.type_at(0).is_floating_point()
                            && !wide_int(args.type_at(0)));
                if optional {
                    let option = self.ty(left)?;
                    let n = e.hir_id.local_id.as_u32();
                    let [a, b] =
                        ["baLeft", "baRight"].map(|x| self.unique_local(format!("{x}{n}")));
                    return Ok(block(&[
                        format!("let {a}: {option} = {}", self.expr(x)?),
                        format!("let {b}: {option} = {}", self.expr(y)?),
                        format!("({a} {} {b})", op.node.as_str()),
                    ]));
                }
                let textual = |ty: Ty<'tcx>| {
                    let peeled = ty.peel_refs();
                    peeled.is_str()
                        || peeled.ty_adt_def().is_some_and(|def| {
                            self.tcx.is_lang_item(def.did(), crate::LangItem::String)
                        })
                };
                let both_textual = textual(left) && textual(self.check.expr_ty(y));
                if let Some(id) = self.check.type_dependent_def_id(e.hir_id)
                    && !left.peel_refs().is_primitive()
                    && !both_textual
                    && !ordered
                {
                    let (target, types) = self.resolved(id, self.check.node_args(e.hir_id));
                    if !target.is_local() {
                        return Err("overloaded binary operation".into());
                    }
                    return self.invoke(self.call_key(target, types)?, &[x, y], None);
                }
                let lhs = self.expr(x)?;
                let rhs = if matches!(op.node.as_str(), "<<" | ">>") {
                    self.shift_count(ty, y)?
                } else {
                    self.expr(y)?
                };
                if op.node.as_str() == "+" && both_textual {
                    return Ok(format!("std.text.concat({lhs}, {rhs})"));
                }
                if ty.is_bool() && matches!(op.node.as_str(), "&" | "|") {
                    // Rust evaluates both operands before applying the operator.
                    let suffix = e.hir_id.local_id.as_u32();
                    let a = self.unique_local(format!("baLeft{suffix}"));
                    let b = self.unique_local(format!("baRight{suffix}"));
                    let operator = if op.node.as_str() == "&" { "&&" } else { "||" };
                    return Ok(block(&[
                        format!("let {a}: bool = {lhs}"),
                        format!("let {b}: bool = {rhs}"),
                        format!("{a} {operator} {b}"),
                    ]));
                }
                let operator = if op.node.as_str() == "^" && ty.is_bool() {
                    "!="
                } else {
                    op.node.as_str()
                };
                Ok(format!("({lhs} {operator} {rhs})"))
            }
            E::Assign(x, ..) | E::AssignOp(_, x, _) if self.contains_partial_slice(x) => {
                Err("assignment through partial slice".into())
            }
            E::Assign(x, y, _)
                if self.contains_partial_slice(y)
                    && self.place_root(x).is_some()
                    && self.place_root(x) == self.place_root(y)
                    && !(matches!(x.kind, E::Path(_))
                        && ((crate::types::shared_slice(self.check.expr_ty(x))
                            && crate::types::shared_slice(self.check.expr_ty(y)))
                            || (crate::types::shared_str(self.check.expr_ty(x))
                                && crate::types::shared_str(self.check.expr_ty(y))))) =>
            {
                Err("borrowed place alias".into())
            }
            E::Assign(x, y, _) if wide_int(self.check.expr_ty(x)) => {
                Ok(format!("{} = {}", self.wide_place(x)?, self.wide_value(y)?))
            }
            E::Assign(x, y, _) => {
                let place = self.expr(x)?;
                let value = self.value(y)?;
                let writebacks = self.assignment_writebacks(x);
                let mut lines = if self.assigns_value_first(x, y) {
                    let first =
                        self.unique_local(format!("baAssigned{}", e.hir_id.local_id.as_u32()));
                    vec![
                        format!("let {first} = {value}"),
                        format!("{place} = {first}"),
                    ]
                } else {
                    vec![format!("{place} = {value}")]
                };
                if lines.len() == 1 && writebacks.is_empty() {
                    return Ok(lines.remove(0));
                }
                lines.extend(writebacks);
                Ok(block(&lines))
            }
            E::AssignOp(op, x, y) => {
                // A generic operator on a plain numeric local becomes a
                // primitive operation after specialization. Keep computed
                // places blocked because trait calls evaluate the place first.
                let place = self.check.expr_ty(x);
                let operand = self.check.expr_ty(y);
                let op = op.node.as_str();
                let shift = matches!(op, "<<=" | ">>=");
                if self.check.type_dependent_def_id(e.hir_id).is_some()
                    && !(self.key.args.is_some()
                        && matches!(x.kind, E::Path(_))
                        && place.is_numeric()
                        && (place == operand || shift && operand.is_integral()))
                {
                    return Err("overloaded compound assignment".into());
                }
                if wide_int(place) {
                    let lhs = self.wide_place(x)?;
                    let value = if shift {
                        let current = self.wide_value(x)?;
                        let count = self.shift_count(place, y)?;
                        self.wide_shift_ordered(x, current, count, &op[..2], true)?
                    } else if matches!(op, "&=" | "|=" | "^=") {
                        self.wide_bitwise_assign(x, y, &op[..1])?
                    } else {
                        return Err("compound 128-bit assignment".into());
                    };
                    return Ok(format!("{lhs} = {value}"));
                }
                let lhs = self.expr(x)?;
                // Rust evaluates the RHS of a builtin compound assignment
                // before evaluating the destination place, including indices.
                let source = self.ty(place)?;
                let value = if shift {
                    self.shift_count(place, y)?
                } else {
                    self.expr(y)?
                };
                let rhs = self.unique_local(format!("baOperand{}", e.hir_id.local_id.as_u32()));
                let assignment = if place.is_bool() {
                    // Only a local can be repeated without evaluating a place
                    // twice. The RHS is already saved, so it always runs.
                    if !matches!(x.kind, E::Path(_)) {
                        return Err("compound boolean place".into());
                    }
                    let logical = match op {
                        "&=" => "&&",
                        "|=" => "||",
                        "^=" => "!=",
                        _ => return Err("compound boolean operator".into()),
                    };
                    format!("{lhs} = {lhs} {logical} {rhs}")
                } else {
                    format!("{lhs} {op} {rhs}")
                };
                let mut lines = vec![format!("let {rhs}: {source} = {value}"), assignment];
                lines.extend(self.assignment_writebacks(x));
                Ok(block(&lines))
            }
            E::If(cond, yes, no) if let Some(value) = literal_condition(cond) => {
                match (value, no) {
                    (true, _) => self.expr(yes),
                    (false, Some(other)) => self.expr(other),
                    (false, None) => Ok("()".into()),
                }
            }
            // After macro expansion, assert!(ok) is an if with a single
            // panic call. Keep the condition and its effects in place.
            // cfg! and other macro-produced literal conditions make one arm
            // unreachable in Rust itself. Lowering only the live arm is exact
            // and keeps dead intrinsics (asm!, force_eval) out of the output.
            E::If(cond, yes, no) if let Some(value) = self.const_bool(cond) => {
                if value {
                    self.expr(yes)
                } else {
                    match no {
                        Some(no) => self.expr(no),
                        None => Ok("{}".into()),
                    }
                }
            }
            E::If(cond, yes, None)
                if let E::Block(body, None) = yes.kind
                    && body.stmts.is_empty()
                    && let Some(tail) = body.expr
                    && let E::Call(fun, [message]) = tail.kind
                    && let E::Lit(lit) = message.kind
                    && matches!(lit.node, LitKind::Str(..))
                    && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.is_lang_item(id, crate::LangItem::Panic) =>
            {
                Ok(format!("assert !({})", self.expr(cond)?))
            }
            E::If(cond, yes, None) if self.integer_debug_panic(yes) => {
                Ok(format!("assert !({})", self.expr(cond)?))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && self.is_slice_pattern(local.pat) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                let subject = self.value(local.init)?;
                let Some((pattern, prologue)) = self.slice_pattern_plan(local.pat)? else {
                    return Err("slice pattern".into());
                };
                let yes = self.direct_with_prologue(prologue, yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, no)
                if let E::Let(local) = cond.kind
                    && matches!(local.pat.kind, PatKind::Or(_) | PatKind::Tuple(..)) =>
            {
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                if matches!(local.pat.kind, PatKind::Tuple(..))
                    && self.irrefutable_tuple_pattern(local.pat)
                {
                    return Err("irrefutable tuple condition".into());
                }
                let subject = self.value(local.init)?;
                let mut pattern = self.pattern(local.pat)?;
                let guards = self.take_pattern_guards();
                if !guards.is_empty() {
                    pattern = format!("{pattern} if ({})", guards.join(" && "));
                }
                let yes = self.expr(yes)?;
                let no = no
                    .map(|e| self.expr(e))
                    .transpose()?
                    .unwrap_or_else(|| "()".into());
                Ok(format!(
                    "match {subject} {{ {pattern} => {yes}, _ => {no} }}"
                ))
            }
            E::If(cond, yes, no)
                if let Some(code) = self.option_as_mut_writeback(cond, yes, no)? =>
            {
                Ok(code)
            }
            E::If(cond, yes, no) => {
                let mut code = format!("if {} {}", self.expr(cond)?, self.expr(yes)?);
                if let Some(no) = no {
                    code.push_str(&format!(" else {}", self.expr(no)?));
                }
                Ok(code)
            }
            E::Let(local) => {
                if matches!(local.pat.kind, PatKind::Or(_)) {
                    return Err("conditional alternative pattern".into());
                }
                if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                    return Err("conditional Result binding".into());
                }
                let pattern = self.pattern(local.pat)?;
                if !self.take_pattern_guards().is_empty() {
                    return Err("conditional constant pattern".into());
                }
                Ok(format!("{} is {}", self.value(local.init)?, pattern))
            }
            E::Loop(b, label, LoopSource::While, _) => {
                let E::If(cond, body, _) = b.expr.ok_or("while condition")?.kind else {
                    return Err("while".into());
                };
                if let E::Let(local) = cond.kind
                    && self.is_slice_pattern(local.pat)
                {
                    if result_parts(self.tcx, self.check.expr_ty(local.init)).is_some() {
                        return Err("conditional Result binding".into());
                    }
                    let subject = self.value(local.init)?;
                    let Some((pattern, prologue)) = self.slice_pattern_plan(local.pat)? else {
                        return Err("slice pattern".into());
                    };
                    let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                    let body = Self::prepend_prologue(prologue, body);
                    return Ok(format!(
                        "while true {{ match {subject} {{ {pattern} => {body}, _ => break }} }}"
                    ));
                }
                let condition = self.expr(cond)?;
                let body = self.loop_body(e.hir_id, label.is_some(), body)?;
                Ok(format!("while {condition} {body}"))
            }
            E::Loop(b, label, LoopSource::Loop, _) => {
                let body = self.loop_block(e.hir_id, label.is_some(), b)?;
                Ok(format!("loop {body}"))
            }
            E::Break(dest, None) if self.loop_jump(&dest) => Ok("break".into()),
            E::Continue(dest) if self.loop_jump(&dest) => Ok("continue".into()),
            E::Ret(_) if self.in_closure => Err("early return from iterator closure".into()),
            E::Ret(None) => {
                if self.writebacks.is_empty() {
                    return Ok("return".into());
                }
                let mut lines = self
                    .writebacks
                    .iter()
                    .map(|writeback| writeback.store.clone())
                    .collect::<Vec<_>>();
                lines.push("return".into());
                Ok(block(&lines))
            }
            E::Ret(Some(x)) if self.fmt_target.is_some() => {
                let buf = self.fmt_buffer().unwrap();
                if self.fmt_ok_unit(x) {
                    Ok(format!("return {buf}"))
                } else {
                    let value = self.expr(x)?;
                    Ok(block(&[value, format!("return {buf}")]))
                }
            }
            E::Ret(Some(x)) => {
                let value = self.return_value(x)?;
                let exit = if value.starts_with("fail ") {
                    value
                } else {
                    format!("return {value}")
                };
                if self.writebacks.is_empty() {
                    return Ok(exit);
                }
                let mut lines = self
                    .writebacks
                    .iter()
                    .map(|writeback| writeback.store.clone())
                    .collect::<Vec<_>>();
                lines.push(exit);
                Ok(block(&lines))
            }
            E::Field(x, field) => {
                let name = if matches!(self.check.expr_ty(x).peel_refs().kind(), ty::Tuple(_)) {
                    field.to_string()
                } else if self
                    .program
                    .types
                    .integer_range(self.check.expr_ty(x).peel_refs())
                {
                    (if field.name.as_str() == "start" {
                        "0"
                    } else {
                        "1"
                    })
                    .into()
                } else {
                    ident(field)
                };
                Ok(format!("{}.{name}", self.expr(x)?))
            }
            E::Index(x, index, _) if self.range_full(index) && ty.peel_refs().is_str() => {
                Ok(format!("({}).clone()", self.expr(x)?))
            }
            E::Index(x, index, _) if self.partial_range(index) => {
                if let Some(range) = self.inline_range(index) {
                    Ok(format!("{}[{}]", self.expr(x)?, range))
                } else {
                    self.partial_slice(x, index)
                }
            }
            E::Index(x, index, _) => {
                if !self.range_full(index) && !self.builtin_index(x, index) {
                    return Err("overloaded index".into());
                }
                let base = if let Some(view) = self.byte_text_view(x)? {
                    view
                } else {
                    self.expr(x)?
                };
                let element = format!("{}[{}]", base, self.expr(index)?);
                // A string read from a literal table must outlive the temporary array.
                if ty.peel_refs().is_str()
                    && let E::Path(path) = &x.kind
                    && matches!(
                        self.check.qpath_res(path, x.hir_id),
                        Res::Def(
                            hir::def::DefKind::Const | hir::def::DefKind::Static { .. },
                            _
                        )
                    )
                {
                    return Ok(format!("{element}.clone()"));
                }
                Ok(element)
            }
            E::Cast(x, _) if ty.is_integral() && self.check.expr_ty(x).is_enum() => {
                self.enum_cast(x, ty)
            }
            E::Cast(x, _)
                if (ty.is_numeric() && self.check.expr_ty(x).is_numeric())
                    || (ty.is_integral() && self.check.expr_ty(x).is_bool())
                    || (ty.is_integral() && self.check.expr_ty(x).is_char())
                    || (ty.is_char() && self.check.expr_ty(x) == self.tcx.types.u8) =>
            {
                self.scalar_conversion(x, ty)
            }
            E::Repeat(value, _) => {
                let ty::Array(item, len) = *ty.kind() else {
                    return Err("array repeat type".into());
                };
                let len = crate::types::array_len(self.tcx, len).ok_or("array repeat length")?;
                let local_copy = item.ty_adt_def().is_some_and(|def| def.did().is_local())
                    && self.program.types.is_copy(item);
                if !(((self.plain_copy_data(item) || local_copy)
                    && !self.program.types.borrowed(item))
                    || item.ty_adt_def().is_some_and(|def| {
                        self.tcx
                            .is_lang_item(def.did(), crate::LangItem::MaybeUninit)
                    }))
                {
                    return Err("array repeat element".into());
                }
                let name = self.unique_local(format!("baElement{}", e.hir_id.local_id.as_u32()));
                let init = format!("let {name}: {} = {}", self.ty(item)?, self.expr(value)?);
                // Blood requires a positive count for repeat syntax. Rust
                // still evaluates the operand once for a zero-length array.
                let array = if len == 0 {
                    "[]".into()
                } else {
                    format!("[{name}; {len}]")
                };
                Ok(block(&[init, array]))
            }
            E::Array(xs) | E::Tup(xs) => {
                let values = xs
                    .iter()
                    .map(|x| {
                        let value = self.direct_value(x)?;
                        // A tuple does not propagate a numeric type to its
                        // elements in Blood, while rustc has already inferred it.
                        let value = if {
                            let mut inner = x;
                            while let E::AddrOf(_, _, next) | E::DropTemps(next) | E::Use(next, _) =
                                inner.kind
                            {
                                inner = next;
                            }
                            matches!(inner.kind, E::Lit(_))
                                && self.check.expr_ty(x).peel_refs().is_integral()
                                && !wide_int(self.check.expr_ty(x).peel_refs())
                        } {
                            format!("{value}{}", self.ty(self.check.expr_ty(x).peel_refs())?)
                        } else {
                            value
                        };
                        // A literal owns its items, and str items are read views.
                        // So does a snapshot returned to the caller.
                        Ok(if crate::types::shared_str(self.check.expr_ty(x))
                            || self.program.functions[&self.key].snapshot_text
                                && self
                                    .program
                                    .types
                                    .snapshot_ref(self.check.expr_ty_adjusted(x))
                        {
                            format!("({value}).clone()")
                        } else {
                            value
                        })
                    })
                    .collect::<Result<Vec<_>, String>>()?
                    .join(", ");
                if matches!(e.kind, E::Array(_)) {
                    Ok(format!("[{values}]"))
                } else {
                    Ok(format!("({values})"))
                }
            }
            E::Struct(_, [start, end], hir::StructTailExpr::None)
                if self.program.types.integer_range(ty) =>
            {
                if start.ident.name.as_str() != "start" {
                    return Err("reversed range fields".into());
                }
                Ok(format!(
                    "({}, {})",
                    self.value(start.expr)?,
                    self.value(end.expr)?
                ))
            }
            E::Struct(path, fields, hir::StructTailExpr::None) => {
                let mut name = self.constructor_ty(ty)?;
                if let Res::Def(hir::def::DefKind::Variant, id) =
                    self.check.qpath_res(path, e.hir_id)
                {
                    name.push_str(&format!(".{}", self.tcx.item_name(id)));
                }
                let mut entries = Vec::new();
                for field in fields {
                    let value = if wide_int(self.check.expr_ty(field.expr)) {
                        self.direct_value(field.expr)?
                    } else {
                        self.value(field.expr)?
                    };
                    entries.push(format!("{}: {}", ident(field.ident), value));
                }
                Ok(format!("{name} {{ {} }}", entries.join(", ")))
            }
            E::Call(fun, [message])
                if let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
                    && self.tcx.is_lang_item(id, crate::LangItem::Panic)
                    && matches!(message.kind, E::Lit(lit) if matches!(lit.node, LitKind::Str(text, _) if text.as_str() == "internal error: entered unreachable code")) =>
            {
                Ok("assert false".into())
            }
            E::Call(fun, args) => self.with_callee(fun, |lower| lower.call(e, fun, args)),
            E::MethodCall(_, receiver, args, _) => self.method(e, receiver, args),
            E::Match(head, arms, MatchSource::ForLoopDesugar) => self.for_loop(head, arms),
            E::Match(head, _, MatchSource::TryDesugar(_)) => {
                let E::Call(_, [value]) = head.kind else {
                    return Err("try desugaring".into());
                };
                if self.fmt_target.is_some()
                    && matches!(
                        result_parts(self.tcx, self.check.expr_ty(head)),
                        Some((_, error)) if matches!(
                            error.kind(),
                            ty::Adt(def, _) if matches!(self.tcx.def_path_str(def.did()).as_str(), "core::fmt::Error" | "std::fmt::Error")
                        )
                    )
                {
                    // A write into the memory buffer never fails, so `?` is
                    // exactly the writes themselves.
                    return self.expr(value);
                }
                let ret = normalized_signature(self.tcx, self.key)?.output();
                let option = |t: Ty<'tcx>| {
                    t.ty_adt_def()
                        .is_some_and(|d| self.tcx.is_lang_item(d.did(), crate::LangItem::Option))
                };
                if option(self.check.expr_ty(value)) && option(ret) && !self.in_closure {
                    let n = e.hir_id.local_id.as_u32();
                    let subject = self.unique_local(format!("baTry{n}"));
                    let payload = self.unique_local(format!("baSome{n}"));
                    return Ok(block(&[
                        format!(
                            "let {subject}: {} = {}",
                            self.ty(self.check.expr_ty(value))?,
                            self.expr(value)?
                        ),
                        format!(
                            "match {subject} {{ .Some({payload}) => {payload}, .None => return .None }}"
                        ),
                    ]));
                }
                let (_, error) =
                    result_parts(self.tcx, self.check.expr_ty(value)).ok_or("non-Result ?")?;
                if result_parts(self.tcx, ret).map(|pair| pair.1) != Some(error) {
                    return Err("implicit error conversion".into());
                }
                self.expr(value)
            }
            E::Match(head, arms, MatchSource::Normal) => {
                if let Some(assertion) = self.assert_macro_comparison(head, arms)? {
                    return Ok(assertion);
                }
                if arms.iter().any(|arm| match arm.pat.kind {
                    PatKind::Range(..) => true,
                    PatKind::Or(parts) => {
                        parts.iter().any(|p| matches!(p.kind, PatKind::Range(..)))
                    }
                    _ => false,
                }) && !arms.iter().any(|arm| {
                    matches!(
                        arm.pat.kind,
                        PatKind::Wild | PatKind::Binding(_, _, _, None)
                    )
                }) {
                    return Err("range match without fallback".into());
                }
                let result = result_parts(self.tcx, self.check.expr_ty(head)).is_some();
                let subject = if result {
                    self.capture_result(head)?
                } else {
                    self.value(head)?
                };
                let mut cases = Vec::new();
                for arm in arms {
                    let mut destructured_error = None;
                    if result && let PatKind::TupleStruct(ref path, [inner], _) = arm.pat.kind {
                        let ctor = self
                            .check
                            .qpath_res(path, arm.pat.hir_id)
                            .opt_def_id()
                            .ok_or("Result pattern")?;
                        if self
                            .tcx
                            .is_lang_item(self.tcx.parent(ctor), crate::LangItem::ResultErr)
                        {
                            match inner.kind {
                                PatKind::Binding(hir::BindingMode::NONE, key, _, None) => {
                                    self.bindings
                                        .insert(key, format!("{}.value", self.local_name(key)));
                                }
                                PatKind::Wild => (),
                                PatKind::TupleStruct(_, [field], _)
                                    if self
                                        .check
                                        .pat_ty(inner)
                                        .ty_adt_def()
                                        .is_some_and(|def| def.is_struct()) =>
                                {
                                    let outer = self.unique_local(format!(
                                        "baErr{}",
                                        arm.pat.hir_id.local_id.as_u32()
                                    ));
                                    match field.kind {
                                        PatKind::Binding(hir::BindingMode::NONE, key, _, None) => {
                                            self.bindings
                                                .insert(key, format!("{outer}.value.field0"));
                                        }
                                        PatKind::Wild => (),
                                        _ => return Err("destructured error".into()),
                                    }
                                    destructured_error = Some(format!(".Err({outer})"));
                                }
                                _ => return Err("destructured error".into()),
                            }
                        }
                    } else if result && !matches!(arm.pat.kind, PatKind::Wild) {
                        return Err("Result pattern".into());
                    }
                    if let Some(writeback) = self.refmut_writeback(head, arm) {
                        let serial = arm.pat.hir_id.local_id.as_u32();
                        let source = self.unique_local(format!("baWsrc{serial}"));
                        let copy = self.unique_local(format!("baWcopy{serial}"));
                        let E::Block(arm_block, None) = arm.body.kind else {
                            return Err("ref mut writeback arm shape".into());
                        };
                        let outer = self
                            .bindings
                            .get(&writeback.scrut)
                            .cloned()
                            .unwrap_or_else(|| self.local_name(writeback.scrut));
                        let saved = self.bindings.insert(writeback.key, copy.clone());
                        let lowered = (|| {
                            let mut lines = vec![format!("let {copy} = {source}")];
                            lines.extend(self.statement_lines(arm_block)?);
                            let enum_ty = self.ty(self.check.expr_ty(head))?;
                            let store = format!(
                                "{outer} = {enum_ty}.{} {{ field0: {copy} }}",
                                writeback.variant
                            );
                            // The tail can write through the binding too.
                            match arm_block.expr {
                                Some(tail) if self.check.expr_ty(tail).is_unit() => {
                                    lines.push(self.expr(tail)?);
                                    lines.push(store);
                                }
                                Some(tail) => {
                                    let value = self.unique_local(format!("baWtail{serial}"));
                                    lines.push(format!(
                                        "let {value} = {}",
                                        self.direct_value(tail)?
                                    ));
                                    lines.push(store);
                                    lines.push(value);
                                }
                                None => lines.push(store),
                            }
                            Ok::<_, String>(block(&lines))
                        })();
                        match saved {
                            Some(previous) => {
                                self.bindings.insert(writeback.key, previous);
                            }
                            None => {
                                self.bindings.remove(&writeback.key);
                            }
                        }
                        let body = lowered?;
                        let pattern = format!(".{} {{ field0: {source} }}", writeback.variant);
                        cases.push(format!("{pattern} => {body}"));
                        continue;
                    }
                    let slice_plan = self.slice_pattern_plan(arm.pat)?;
                    let mut pattern = match destructured_error {
                        Some(pattern) => pattern,
                        None => match slice_plan.as_ref() {
                            Some((pattern, _)) => pattern.clone(),
                            None => self.arm_pattern(arm.pat)?,
                        },
                    };
                    let implicit_guards = self.take_pattern_guards();
                    // Generated names mark patterns that already have a guard.
                    let mut has_guard = pattern.starts_with("ba") && pattern.contains(" if ");
                    if !implicit_guards.is_empty() {
                        let joint = if has_guard { "&&" } else { "if" };
                        pattern = format!("{pattern} {joint} ({})", implicit_guards.join(" && "));
                        has_guard = true;
                    }
                    if let Some(guard) = arm.guard {
                        if matches!(guard.kind, E::Let(_)) {
                            return Err("match guard".into());
                        }
                        let joint = if has_guard { "&&" } else { "if" };
                        let guard = self.expr(guard)?;
                        let guard = match &slice_plan {
                            Some((_, prologue)) if !prologue.is_empty() => {
                                Self::prepend_prologue(prologue.clone(), guard)
                            }
                            _ => guard,
                        };
                        pattern = format!("{pattern} {joint} ({guard})");
                    }
                    let body = match slice_plan {
                        Some((_, prologue)) => self.direct_with_prologue(prologue, arm.body)?,
                        None => self.direct_value(arm.body)?,
                    };
                    cases.push(format!("{pattern} => {body}"));
                }
                Ok(format!("match {subject} {{ {} }}", cases.join(", ")))
            }
            E::InlineAsm(asm) => self
                .pure_float_asm(asm)?
                .ok_or_else(|| "unsupported inline assembly".into()),
            E::Closure(_) => Err("escaping closure".into()),
            _ => Err(format!(
                "unsupported expression at {}",
                self.tcx
                    .sess
                    .source_map()
                    .span_to_diagnostic_string(e.span.source_callsite())
            )),
        }
    }
}

struct Writeback {
    scrut: hir::HirId,
    key: hir::HirId,
    variant: String,
}

struct ActiveWriteback {
    key: hir::HirId,
    store: String,
}

struct WritebackScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    scrut: hir::HirId,
    uses: usize,
    derefs: usize,
    violation: bool,
}

struct OptionAsMutScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    root: hir::HirId,
    allowed: HashSet<hir::HirId>,
    methods: Vec<DefId>,
    violation: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for OptionAsMutScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Break(..) | E::Continue(..) => self.violation = true,
            E::Match(_, _, MatchSource::TryDesugar(_)) => self.violation = true,
            E::AddrOf(_, _, target) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                intravisit::walk_expr(&mut nested, target);
                if nested.found {
                    self.violation = true;
                }
            }
            E::Unary(UnOp::Deref, inner) => {
                if let E::Path(ref path) = inner.kind
                    && matches!(
                        self.check.qpath_res(path, inner.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.allowed.insert(inner.hir_id);
                }
            }
            E::MethodCall(_, receiver, ..) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                <KeyUseScan as intravisit::Visitor>::visit_expr(&mut nested, receiver);
                if nested.found {
                    if let E::Path(ref path) = receiver.kind
                        && matches!(
                            self.check.qpath_res(path, receiver.hir_id),
                            Res::Local(id) if id == self.key
                        )
                    {
                        self.allowed.insert(receiver.hir_id);
                    }
                    if let Some(id) = self.check.type_dependent_def_id(e.hir_id) {
                        self.methods.push(id);
                    } else {
                        self.violation = true;
                    }
                }
            }
            // Closure captures can be lowered through capture places rather
            // than direct references to the alias, so any closure is kept
            // conservative here.
            E::Closure(_) => self.violation = true,
            E::Path(ref path) => match self.check.qpath_res(path, e.hir_id) {
                Res::Local(id) if id == self.key && !self.allowed.contains(&e.hir_id) => {
                    self.violation = true;
                }
                Res::Local(id) if id == self.root => self.violation = true,
                _ => (),
            },
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}

struct KeyUseScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    key: hir::HirId,
    found: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for KeyUseScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Path(ref path) = e.kind
            && matches!(
                self.check.qpath_res(path, e.hir_id),
                Res::Local(id) if id == self.key
            )
        {
            self.found = true;
        }
        intravisit::walk_expr(self, e);
    }
}

struct EffectScan<'a, 'tcx> {
    check: &'a Checked<'tcx>,
    locals: HashSet<hir::HirId>,
    computed: bool,
    effects: bool,
    closure: bool,
}

impl<'a, 'tcx> EffectScan<'a, 'tcx> {
    fn new(check: &'a Checked<'tcx>) -> Self {
        Self {
            check,
            locals: HashSet::new(),
            computed: false,
            effects: false,
            closure: false,
        }
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for EffectScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Path(ref path) => {
                if let Res::Local(id) = self.check.qpath_res(path, e.hir_id) {
                    self.locals.insert(id);
                    self.closure |= self.check.expr_ty(e).peel_refs().is_closure();
                }
            }
            E::Index(..) => self.computed = true,
            E::Call(..) | E::MethodCall(..) => {
                self.computed = true;
                self.effects = true;
            }
            E::Assign(..) | E::AssignOp(..) => self.effects = true,
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}

struct PanicAssertScan<'a, 'tcx> {
    tcx: TyCtxt<'tcx>,
    check: &'a Checked<'tcx>,
    found: bool,
}

impl<'tcx> intravisit::Visitor<'tcx> for PanicAssertScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        if let E::Call(fun, _) = e.kind
            && let ty::FnDef(id, _) = *self.check.expr_ty(fun).kind()
            && matches!(
                self.tcx.def_path_str(id).as_str(),
                "core::panicking::panic_assert_failed" | "core::panicking::assert_failed"
            )
        {
            self.found = true;
        }
        intravisit::walk_expr(self, e);
    }
}

impl<'tcx> intravisit::Visitor<'tcx> for WritebackScan<'_, 'tcx> {
    fn visit_expr(&mut self, e: &'tcx Expr<'tcx>) {
        match e.kind {
            E::Break(..) | E::Ret(..) | E::Continue(..) => self.violation = true,
            E::AddrOf(_, _, target) => {
                let mut nested = KeyUseScan {
                    check: self.check,
                    key: self.key,
                    found: false,
                };
                intravisit::walk_expr(&mut nested, target);
                if nested.found {
                    self.violation = true;
                }
            }
            E::Unary(UnOp::Deref, inner) => {
                if let E::Path(ref path) = inner.kind
                    && matches!(
                        self.check.qpath_res(path, inner.hir_id),
                        Res::Local(id) if id == self.key
                    )
                {
                    self.derefs += 1;
                }
            }
            E::Path(ref path) => match self.check.qpath_res(path, e.hir_id) {
                Res::Local(id) if id == self.key => self.uses += 1,
                Res::Local(id) if id == self.scrut => self.violation = true,
                _ => (),
            },
            _ => (),
        }
        intravisit::walk_expr(self, e);
    }
}
