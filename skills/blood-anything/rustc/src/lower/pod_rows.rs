//! Two checked byte casts followed by a zip over exact component groups.
//! Blood slices carry no address. Keep the low address bits explicit,
//! including for an empty slice (bytemuck checks alignment first).
use super::mask_rows::{binding, body, loop_parts, name, pair};
use super::*;
use crate::program::{Function, builtin_reborrow, inherent_slice_method, local_path_binding};

#[derive(Clone, Copy)]
pub(crate) struct PodRows {
    count: DefId,
    load_mut: DefId,
    load: DefId,
    apply: DefId,
}

impl PodRows {
    pub(crate) fn prove<'tcx>(
        tcx: TyCtxt<'tcx>,
        key: Key<'tcx>,
        sig: ty::FnSig<'tcx>,
        source: &'tcx hir::Body<'tcx>,
    ) -> Option<Self> {
        if key.args.is_some()
            || !sig.output().is_unit()
            || sig.safety().is_unsafe()
            || source.params.len() != 2
            || tcx.generics_of(key.id).count() != 1
            || tcx.def_kind(key.id) != DefKind::Fn
        {
            return None;
        }
        let ([first, second], tail) = body(source.value)? else {
            return None;
        };
        let (zip, pat, inner) = loop_parts(tail)?;
        let E::MethodCall(_, left, [right], _) = zip.kind else {
            return None;
        };
        let check = tcx.typeck(key.id.expect_local());
        let id = check.type_dependent_def_id(zip.hir_id)?;
        if !tcx.is_lang_item(tcx.trait_of_assoc(id)?, crate::LangItem::Iterator)
            || tcx.item_name(id).as_str() != "zip"
        {
            return None;
        }
        let (a, b) = pair(pat)?;
        let ([], call) = body(inner)? else {
            return None;
        };
        let E::MethodCall(_, target, [input], _) = call.kind else {
            return None;
        };
        let apply = check.type_dependent_def_id(call.hir_id)?;
        let owner = tcx.trait_of_assoc(apply)?;
        let args = check.node_args(call.hir_id);
        let pixel = args.get(0)?.as_type()?;
        let env = ty::TypingEnv::post_analysis(tcx, key.id);
        if !owner.is_local()
            || args.len() != 1
            || !pixel.is_param(0)
            || !tcx.type_is_copy_modulo_regions(env, pixel)
            || !check.expr_ty(call).is_unit()
        {
            return None;
        }
        let mut count = None;
        let mut component = None;
        let mut methods = [apply; 2];
        for (i, (stmt, iter, item, ctor, cast, chunks, mode)) in [
            (
                first,
                left,
                a,
                target,
                "bytemuck::cast_slice_mut",
                "chunks_exact_mut",
                hir::Mutability::Mut,
            ),
            (
                second,
                right,
                b,
                input,
                "bytemuck::cast_slice",
                "chunks_exact",
                hir::Mutability::Not,
            ),
        ]
        .into_iter()
        .enumerate()
        {
            let (bound, init) = binding(stmt)?;
            let E::Call(fun, [bytes]) = init.kind else {
                return None;
            };
            let ty::FnDef(id, cast_args) = *check.expr_ty(fun).kind() else {
                return None;
            };
            let arg = cast_args.skip_binder().get(1)?.as_type()?;
            let ty::Alias(_, projection) = *arg.kind() else {
                return None;
            };
            let ty::AliasTyKind::Projection { def_id } = projection.kind else {
                return None;
            };
            if !matches!(fun.kind, E::Path(_))
                || !pod::verified_bytemuck(tcx, id, cast)
                || tcx.trait_of_assoc(def_id) != Some(owner)
                || projection.args != args
                || component.replace(arg).is_some_and(|prior| prior != arg)
                || !matches!(sig.inputs()[i].kind(),ty::Ref(_,slice,m)
                    if *m==mode && matches!(slice.kind(),ty::Slice(t) if *t==tcx.types.u8))
                || local_path_binding(check, bytes)? != name(source.params[i].pat)?
                || !builtin_reborrow(check.expr_adjustments(bytes))
                || !check.expr_adjustments(init).is_empty()
            {
                return None;
            }
            let E::MethodCall(_, recv, [width], _) = iter.kind else {
                return None;
            };
            let E::Call(convert, [n]) = width.kind else {
                return None;
            };
            let ty::FnDef(from, _) = *check.expr_ty(convert).kind() else {
                return None;
            };
            let E::Path(ref path) = n.kind else {
                return None;
            };
            let Res::Def(DefKind::AssocConst, constant) = check.qpath_res(path, n.hir_id) else {
                return None;
            };
            if !inherent_slice_method(tcx, check.type_dependent_def_id(iter.hir_id)?, &[chunks])
                || local_path_binding(check, recv)? != bound
                || !builtin_reborrow(check.expr_adjustments(recv))
                || !matches!(convert.kind, E::Path(_))
                || !tcx.is_diagnostic_item(sym::From, tcx.trait_of_assoc(from)?)
                || check.expr_ty(width) != tcx.types.usize
                || check.expr_ty(n) != tcx.types.u8
                || tcx.trait_of_assoc(constant)? != owner
                || check.node_args(n.hir_id) != args
                || count
                    .replace(constant)
                    .is_some_and(|prior| prior != constant)
            {
                return None;
            }
            let E::Call(method, [row]) = ctor.kind else {
                return None;
            };
            let ty::FnDef(method_id, method_args) = *check.expr_ty(method).kind() else {
                return None;
            };
            if !matches!(method.kind, E::Path(_))
                || tcx.trait_of_assoc(method_id)? != owner
                || method_args.skip_binder() != args
                || local_path_binding(check, row)? != name(item)?
                || !builtin_reborrow(check.expr_adjustments(row))
                || !builtin_reborrow(check.expr_adjustments(ctor))
                || !matches!(check.expr_ty_adjusted(row).kind(),ty::Ref(_,slice,m)
                    if *m==mode && matches!(slice.kind(),ty::Slice(t) if *t==arg))
                || [check.expr_ty(ctor), check.expr_ty_adjusted(ctor)]
                    .iter()
                    .any(|t| !matches!(t.kind(),ty::Ref(_,p,m) if *m==mode && *p==pixel))
            {
                return None;
            }
            methods[i] = method_id;
        }
        Some(Self {
            count: count?,
            load_mut: methods[0],
            load: methods[1],
            apply,
        })
    }
    pub(crate) fn signature(&self, f: &mut Function<'_>) {
        f.params.extend([
            ("dst".into(), "[u8]".into()),
            ("src".into(), "[u8]".into()),
            ("dstAddress".into(), "u64".into()),
            ("srcAddress".into(), "u64".into()),
        ]);
        f.effects.mutable.insert(0);
        f.output = "()".into();
        f.generics.push(format!("P: Copy + BaPacked_{}<T>", f.name));
        f.generics.push("T: Copy + BaNativeWord".into());
        f.erased_borrows = true;
    }
}

impl Lower<'_, '_> {
    pub(crate) fn pod_rows(&self) -> Code {
        let f = &self.program.functions[&self.key];
        let packed = format!("BaPacked_{}", f.name);
        let proof = f.pod_rows.ok_or("unproven word views")?;
        let [count, load_mut, load, apply] = [proof.count, proof.load_mut, proof.load, proof.apply]
            .map(|id| self.tcx.def_path_str(id));
        let mut declarations = self.program.types.witness_declarations.borrow_mut();
        let mut words = "pub trait BaNativeWord {
    fn width() -> u64
    fn alignment() -> u64
    fn read(data: [u8], at: u64) -> Self
    fn write(mut data: [u8], at: u64, value: Self) -> ()
}"
        .to_owned();
        let big = self.big_endian_bytes("from_ne_bytes");
        for (word, width) in [(self.tcx.types.u8, 8), (self.tcx.types.u16, 16)] {
            let read = self.scalar_from_bytes(word, "data", Some("at"), big)?;
            let writes = Self::byte_expressions("value", width, big)
                .into_iter()
                .enumerate()
                .map(|(i, b)| format!("data[at + {i}u64] = {b}"))
                .collect::<Vec<_>>();
            let size = width / 8;
            let env = ty::TypingEnv::fully_monomorphized();
            let align = self
                .tcx
                .layout_of(env.as_query_input(word))
                .map_err(|_| "unknown native word alignment")?
                .align
                .abi
                .bytes();
            words.push_str(&format!(
                "
impl BaNativeWord for u{width} {{
    fn width() -> u64 {{ {size}u64 }}
    fn alignment() -> u64 {{ {align}u64 }}
    fn read(data: [u8], at: u64) -> u{width} {{ {read} }}
    fn write(mut data: [u8], at: u64, value: u{width}) -> () {}
}}",
                block(&writes)
            ));
        }
        declarations.insert("BaNativeWord".into(), words);
        declarations.insert(
            packed.clone(),
            format!(
                "// count = {count}, load_mut/store = {load_mut}, load = {load}, apply = {apply}
pub trait {packed}<T> {{
    fn count() -> u8
    fn load_mut(mut row: [T]) -> Self
    fn load(row: [T]) -> Self
    fn apply(mut dst: Self, src: Self) -> ()
    fn store(mut row: [T], value: Self) -> ()
}}"
            ),
        );
        Ok(format!(
            "{{
    let size = BaNativeWord.width<T>()
    let alignment = BaNativeWord.alignment<T>()
    assert dstAddress % alignment == 0u64
    assert dst.len() % size == 0u64
    assert srcAddress % alignment == 0u64
    assert src.len() % size == 0u64
    let count = {packed}.count<P>().to_u64()
    assert count > 0u64
    let left = dst.len() / size / count
    let right = src.len() / size / count
    let limit = if left < right {{ left }} else {{ right }}
    for i in 0u64..limit {{
        let base = i * count * size
        let a: Vec<T> = []
        let b: Vec<T> = []
        for j in 0u64..count {{
            let pos = base + j * size
            a.push(BaNativeWord.read<T>(dst, pos))
            b.push(BaNativeWord.read<T>(src, pos))
        }}
        let target: P = {packed}.load_mut<P>(mut a[..])
        let source: P = {packed}.load<P>(b[..])
        {packed}.apply<P>(mut target, source)
        {packed}.store<P>(mut a[..], target)
        for k in 0u64..count {{
            BaNativeWord.write<T>(mut dst, base + k * size, a[k])
        }}
    }}
}}"
        ))
    }
}
