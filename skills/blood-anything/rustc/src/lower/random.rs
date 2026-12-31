use super::*;

impl<'tcx> Lower<'_, 'tcx> {
    fn random_entropy(&mut self) {
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaRandom".into(),
            r#"pub service BaRandom {
    fn next_u32() -> u32;
}

priv fn baRandWmul32(a: u32, b: u32) -> (u32, u32) {
    let wide: u64 = a.to_u64() * b.to_u64()
    ((wide >> 32u64).to_u32(), (wide & 4294967295u64).to_u32())
}

priv fn baRandU64() -> u64 needs { BaRandom } {
    let lo: u64 = BaRandom.next_u32().to_u64()
    let hi: u64 = BaRandom.next_u32().to_u64()
    (hi << 32u64) | lo
}

priv fn baRandWmul64(a: u64, b: u64) -> (u64, u64) {
    let mask: u64 = 4294967295u64
    let a0: u64 = a & mask
    let a1: u64 = a >> 32u64
    let b0: u64 = b & mask
    let b1: u64 = b >> 32u64
    let low0: u64 = a0 * b0
    let t0: u64 = (low0 >> 32u64) + a1 * b0
    let low1: u64 = (low0 & mask) + ((t0 & mask) << 32u64)
    let high0: u64 = t0 >> 32u64
    let t1: u64 = (low1 >> 32u64) + b1 * a0
    let low: u64 = (low1 & mask) + ((t1 & mask) << 32u64)
    let high: u64 = high0 + (t1 >> 32u64) + a1 * b1
    (high, low)
}

priv fn baRandCanon32(low: u32, high: u32) -> u32 needs { BaRandom } {
    assert low <= high
    if low == 0u32 && high == 4294967295u32 { return BaRandom.next_u32() }
    let range: u32 = high - low + 1u32
    let neg_range: u32 = (4294967296u64 - range.to_u64()).to_u32()
    let first: (u32, u32) = baRandWmul32(BaRandom.next_u32(), range)
    let result: u32 = first.0
    if first.1 > neg_range {
        let second: (u32, u32) = baRandWmul32(BaRandom.next_u32(), range)
        if first.1.to_u64() + second.0.to_u64() >= 4294967296u64 { result = result + 1u32 }
    }
    low + result
}

priv fn baRandCanon64(low: u64, high: u64) -> u64 needs { BaRandom } {
    assert low <= high
    if low == 0u64 && high == 18446744073709551615u64 { return baRandU64() }
    let range: u64 = high - low + 1u64
    let neg_range: u64 = 18446744073709551615u64 - range + 1u64
    let first: (u64, u64) = baRandWmul64(baRandU64(), range)
    let result: u64 = first.0
    if first.1 > neg_range {
        let second: (u64, u64) = baRandWmul64(baRandU64(), range)
        if second.0 > 18446744073709551615u64 - first.1 { result = result + 1u64 }
    }
    low + result
}

priv fn baRandU32Inclusive(low: u32, high: u32) -> u32 needs { BaRandom } {
    baRandCanon32(low, high)
}

priv fn baRandU32Exclusive(low: u32, high: u32) -> u32 needs { BaRandom } {
    assert low < high
    baRandCanon32(low, high - 1u32)
}

priv fn baRandU64Inclusive(low: u64, high: u64) -> u64 needs { BaRandom } {
    baRandCanon64(low, high)
}

priv fn baRandU64Exclusive(low: u64, high: u64) -> u64 needs { BaRandom } {
    assert low < high
    baRandCanon64(low, high - 1u64)
}

priv fn baRandUsizeInclusive(low: u64, high: u64) -> u64 needs { BaRandom } {
    assert low <= high
    if high <= 4294967295u64 {
        baRandCanon32(low.to_u32(), high.to_u32()).to_u64()
    } else {
        baRandCanon64(low, high)
    }
}

priv fn baRandUsizeExclusive(low: u64, high: u64) -> u64 needs { BaRandom } {
    assert low < high
    if high <= 4294967295u64 {
        baRandU32Exclusive(low.to_u32(), high.to_u32()).to_u64()
    } else {
        baRandU64Exclusive(low, high)
    }
}
"#
            .to_string(),
        );
        self.effects.needs.insert("BaRandom".into());
    }

    fn pinned_rand_item(&self, id: DefId, path: &str) -> bool {
        self.tcx.def_path_str(id) == path
            && crate::types::rand_0_10_5_biased_configured()
    }

    fn random_float(&mut self, ty: Ty<'tcx>) -> Option<String> {
        let code = match ty.kind() {
            ty::Float(ty::FloatTy::F64) => {
                "((baRandU64() >> 11u64).to_f64()) * (1.0 / 9007199254740992.0)".to_string()
            }
            ty::Float(ty::FloatTy::F32) => {
                "((BaRandom.next_u32() >> 8u32).to_f32()) * (1.0f32 / 16777216.0f32)".to_string()
            }
            _ => return None,
        };
        self.random_entropy();
        Some(code)
    }

    // `rand::rng()` yields a handle to the thread entropy source. Blood has
    // no entropy of its own — the BaRandom service provides the same u32
    // word stream shape used by ThreadRng, and all handles share that stream.
    pub(super) fn rand_constructor(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        target: DefId,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if let [seed] = args
            && self.pinned_rand_item(target, "rand::SeedableRng::seed_from_u64")
            && self.program.types.std_rng(self.check.expr_ty(expr))
        {
            self.helper("baStdSeed");
            return Ok(Some(format!("baStdSeed({})", self.expr(seed)?)));
        }
        if target.is_local()
            || tcx.trait_of_assoc(target).is_some()
            || tcx.impl_of_assoc(target).is_some()
        {
            return Ok(None);
        }
        if self.pinned_rand_item(target, "rand::make_rng")
            && args.is_empty()
            && self.program.types.std_rng(self.check.expr_ty(expr))
        {
            // With thread_rng enabled, make_rng::<StdRng> is from_rng(&mut rng()).
            // Its 32-byte fill consumes eight little-endian thread words.
            self.random_entropy();
            self.helper("baStdSeed");
            self.program.types.witness_declarations.borrow_mut().insert(
                "baMakeStdRng".into(),
                r#"priv fn baMakeStdRng() -> BaStdRng needs { BaRandom } {
    let key: [u32; 8] = [0u32; 8]
    for i in 0u64..8u64 { key[i] = BaRandom.next_u32() }
    baStdFromKey(key)
}"#.into(),
            );
            return Ok(Some("baMakeStdRng()".into()));
        }
        if self.pinned_rand_item(target, "rand::random") {
            if !args.is_empty() {
                return Ok(None);
            }
            return Ok(self.random_float(self.check.expr_ty(expr)));
        }
        if self.pinned_rand_item(target, "rand::random_range") {
            let [range] = args else {
                return Ok(None);
            };
            return self.rand_range_code(expr, range, None);
        }
        if !self.pinned_rand_item(target, "rand::rng") || !args.is_empty() {
            return Ok(None);
        }
        self.random_entropy();
        self.program.types.witness_declarations.borrow_mut().insert(
            "BaRngHandle".into(),
            "pub struct BaRngHandle {}".to_string(),
        );
        Ok(Some("BaRngHandle {}".into()))
    }

    fn rand_range_kind(&self, item: Ty<'tcx>) -> Option<&'static str> {
        match item.kind() {
            ty::Uint(ty::UintTy::Usize) => Some("Usize"),
            ty::Uint(ty::UintTy::U64) => Some("U64"),
            ty::Uint(ty::UintTy::U32) => Some("U32"),
            _ => None,
        }
    }

    fn rand_range_code(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        range: &'tcx Expr<'tcx>,
        receiver: Option<&'tcx Expr<'tcx>>,
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        let range_ty = self.check.expr_ty(range);
        let ty::Adt(range_def, range_args) = range_ty.kind() else {
            return Ok(None);
        };
        if tcx.crate_name(range_def.did().krate).as_str() != "core" {
            return Ok(None);
        }
        let inclusive = match tcx.def_path_str(range_def.did()).as_str() {
            "std::ops::Range" => false,
            "std::ops::RangeInclusive" => true,
            _ => return Ok(None),
        };
        let item = range_args.type_at(0);
        let Some(kind) = self.rand_range_kind(item) else {
            return Ok(None);
        };
        let n = expr.hir_id.local_id.as_u32();
        if let Some(rng) = receiver
            && !self.program.types.thread_rng(self.check.expr_ty(rng).peel_refs())
        {
            // Only an owned local is a stable mutable place across evaluation
            // of the bounds. Its stream is independent of the thread handle.
            if inclusive || item != tcx.types.u32 || self.expr_local(rng).is_none()
                || !self.program.types.std_rng(self.check.expr_ty(rng))
            {
                return Ok(None);
            }
            self.helper("baStdSeed");
            let value = self.unique_local(format!("baRandRange{n}"));
            return Ok(Some(block(&[
                format!("let {value}: (u32, u32) = {}", self.expr(range)?),
                format!("baStdRangeU32({value}, mut {})", self.expr(rng)?),
            ])));
        }
        self.random_entropy();
        let helper = format!("baRand{kind}{}", if inclusive { "Inclusive" } else { "Exclusive" });
        let receiver_effect = receiver.map(|value| self.expr(value)).transpose()?;
        if inclusive {
            // RangeInclusive carries an exhaustion bit after iteration. Only
            // a fresh `lo..=hi` constructor has the plain mathematical bounds
            // consumed by Uniform::new_inclusive; reused or partly consumed
            // ranges stay unsupported rather than guessing sentinel state.
            let E::Call(fun, [lo, hi]) = range.kind else {
                return Ok(None);
            };
            let ty::FnDef(range_new, _) = *self.check.expr_ty(fun).kind() else {
                return Ok(None);
            };
            if !tcx.is_lang_item(range_new, crate::LangItem::RangeInclusiveNew) {
                return Ok(None);
            }
            let lo_name = self.unique_local(format!("baRandLo{n}"));
            let hi_name = self.unique_local(format!("baRandHi{n}"));
            let lo_value = self.expr(lo)?;
            let hi_value = self.expr(hi)?;
            let blood_ty = if kind == "U32" { "u32" } else { "u64" };
            let mut lines = Vec::new();
            if let Some(effect) = receiver_effect {
                lines.push(format!("let _ = {effect}"));
            }
            lines.extend([
                format!("let {lo_name}: {blood_ty} = {lo_value}"),
                format!("let {hi_name}: {blood_ty} = {hi_value}"),
                format!("{helper}({lo_name}, {hi_name})"),
            ]);
            return Ok(Some(block(&lines)));
        }
        let value = self.unique_local(format!("baRandRange{n}"));
        let tuple_ty = if kind == "U32" { "(u32, u32)" } else { "(u64, u64)" };
        let range_value = self.expr(range)?;
        let mut lines = Vec::new();
        if let Some(effect) = receiver_effect {
            lines.push(format!("let _ = {effect}"));
        }
        lines.extend([
            format!("let {value}: {tuple_ty} = {range_value}"),
            format!("{helper}({value}.0, {value}.1)"),
        ]);
        Ok(Some(block(&lines)))
    }

    // `rng.random_range` for usize/u64/u32 follows rand 0.10.5's
    // sample_single_inclusive implementation (Canon's widening-multiply
    // method), including its optional second word. usize selects the u32 or
    // u64 sampler from the dynamic high endpoint exactly as UniformUsize does.
    pub(super) fn rand_method(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if args.is_empty() && tcx.def_path_str(method) == "std::result::Result::<T, E>::unwrap"
            && let Some((kind, item)) = self.program.types.rand_distribution(self.check.expr_ty(expr))
            && let E::Call(callee, [a, b]) = receiver.kind
            && let ty::FnDef(ctor, _) = *self.check.expr_ty(callee).kind()
            && matches!(callee.kind, E::Path(_))
            && !ctor.is_local()
            && tcx.item_name(ctor).as_str() == "new"
            && tcx.impl_of_assoc(ctor).is_some()
            && tcx.crate_name(ctor.krate).as_str() == if matches!(kind, "Normal" | "NormalF32") { "rand_distr" } else { "rand" }
            && self.check.expr_ty(a) == item && self.check.expr_ty(b) == item
        {
            self.helper("baStdSeed");
            return Ok(Some(format!("baStd{kind}({}, {})", self.expr(a)?, self.expr(b)?)));
        }
        if let [arg] = args
            && let E::AddrOf(hir::BorrowKind::Ref, hir::Mutability::Mut, rng) = arg.kind
            && self.expr_local(rng).is_some()
            && self.expr_local(receiver).is_some()
            && !method.is_local() && tcx.crate_name(method.krate).as_str() == "rand"
            && matches!(tcx.def_path_str(method).as_str(),
                "rand_distr::Distribution::sample" | "rand::distr::Distribution::sample" | "rand::prelude::Distribution::sample")
            && let Some((kind, item)) = self.program.types.rand_distribution(self.check.expr_ty(receiver))
            && self.check.expr_ty(expr) == item
        {
            let rng_ty = self.check.expr_ty(rng);
            if kind == "NormalF32" && self.program.types.thread_rng(rng_ty) {
                self.random_entropy();
                self.effects.needs.insert("BaFfi".into());
                self.helper("baThreadGaussian");
                return Ok(Some(format!("baThreadGaussian({})", self.expr(receiver)?)));
            }
            if !self.program.types.std_rng(rng_ty) {
                return Ok(None);
            }
            self.helper("baStdSeed");
            let helper = match kind {
                "Normal" => {
                    self.effects.needs.insert("BaFfi".into());
                    self.helper("baStdGaussian");
                    "baStdGaussian"
                }
                "Uniform" => "baStdSample",
                "UniformU32" => "baStdSampleU32",
                _ => return Ok(None),
            };
            return Ok(Some(format!("{helper}({}, mut {})", self.expr(receiver)?, self.expr(rng)?)));
        }
        let method_name = match tcx.def_path_str(method).as_str() {
            "rand::RngExt::random" if self.pinned_rand_item(method, "rand::RngExt::random") => {
                "random"
            }
            "rand::RngExt::random_range"
                if self.pinned_rand_item(method, "rand::RngExt::random_range") =>
            {
                "random_range"
            }
            _ => return Ok(None),
        };
        if method_name == "random" {
            let receiver_ty = self.check.expr_ty(receiver).peel_refs();
            if !args.is_empty() || !self.program.types.thread_rng(receiver_ty) {
                return Ok(None);
            }
            let Some(code) = self.random_float(self.check.expr_ty(expr)) else {
                return Ok(None);
            };
            let receiver_effect = self.expr(receiver)?;
            return Ok(Some(block(&[
                format!("let _ = {receiver_effect}"),
                code,
            ])));
        }
        let [range] = args else {
            return Ok(None);
        };
        self.rand_range_code(expr, range, Some(receiver))
    }

    // `SliceRandom::shuffle` with rand's thread handle. rand uses the
    // inside-out Fisher-Yates shuffle and packs several increasing-bound
    // indices into one u32 uniform draw through IncreasingUniform. The chunking
    // and its Canon sampler are observable through the entropy service, so
    // reproduce them exactly instead of drawing once per position.
    pub(super) fn rand_shuffle(
        &mut self,
        expr: &'tcx Expr<'tcx>,
        method: DefId,
        receiver: &'tcx Expr<'tcx>,
        args: &'tcx [Expr<'tcx>],
    ) -> Result<Option<String>, String> {
        let tcx = self.tcx;
        if !self.pinned_rand_item(method, "rand::prelude::SliceRandom::shuffle")
            || !tcx
                .trait_of_assoc(method)
                .is_some_and(|tr| tcx.def_path_str(tr) == "rand::prelude::SliceRandom")
        {
            return Ok(None);
        }
        let [rng] = args else {
            return Ok(None);
        };
        let rng_ty = self.check.expr_ty(rng).peel_refs();
        if !self.program.types.thread_rng(rng_ty) {
            return Ok(None);
        }
        let receiver_ty = self.check.expr_ty(receiver).peel_refs();
        if !matches!(receiver_ty.kind(), ty::Slice(_) | ty::Array(..))
            && !receiver_ty
                .ty_adt_def()
                .is_some_and(|def| tcx.is_diagnostic_item(rustc_span::sym::Vec, def.did()))
        {
            return Ok(None);
        }
        self.random_entropy();
        let mut lines = Vec::new();
        let Some(place) = self.exclusive_place(receiver, &mut lines)? else {
            return Ok(None);
        };
        let rng_effect = self.expr(rng)?;
        lines.push(format!("let _ = {rng_effect}"));
        let n = expr.hir_id.local_id.as_u32();
        let len = self.unique_local(format!("baShuffleLen{n}"));
        let at = self.unique_local(format!("baShuffleAt{n}"));
        let state_n = self.unique_local(format!("baShuffleN{n}"));
        let chunk = self.unique_local(format!("baShuffleChunk{n}"));
        let remaining = self.unique_local(format!("baShuffleRemaining{n}"));
        let next_n = self.unique_local(format!("baShuffleNextN{n}"));
        let product = self.unique_local(format!("baShuffleProduct{n}"));
        let current = self.unique_local(format!("baShuffleCurrent{n}"));
        let count = self.unique_local(format!("baShuffleCount{n}"));
        let done = self.unique_local(format!("baShuffleDone{n}"));
        let wide = self.unique_local(format!("baShuffleWide{n}"));
        let index = self.unique_local(format!("baShuffleIndex{n}"));
        let width = self.unique_local(format!("baShuffleWidth{n}"));

        let calculate = block(&[
            format!("let {product}: u64 = {next_n}"),
            format!("let {current}: u64 = {next_n} + 1u64"),
            format!("let {count}: u64 = 1u64"),
            format!("let {done}: bool = false"),
            format!(
                "while !{done} {{ let {wide}: u64 = {product} * {current}; if {wide} <= 4294967295u64 {{ {product} = {wide}; {current} = {current} + 1u64 }} else {{ {count} = {current} - {next_n}; {done} = true }} }}"
            ),
            format!("{chunk} = baRandU32Exclusive(0u32, {product}.to_u32()).to_u64()"),
            format!("{remaining} = {count} - 1u64"),
        ]);
        let fast_loop = block(&[
            format!("let {next_n}: u64 = {state_n} + 1u64"),
            format!("if {remaining} == 0u64 {calculate} else {{ {remaining} = {remaining} - 1u64 }}"),
            format!("let {index}: u64 = 0u64"),
            format!(
                "if {remaining} == 0u64 {{ {index} = {chunk} }} else {{ {index} = {chunk} % {next_n}; {chunk} = {chunk} / {next_n} }}"
            ),
            format!("{state_n} = {next_n}"),
            format!("{place}.swap({at}, {index})"),
            format!("{at} += 1u64"),
        ]);
        let fast = block(&[
            format!("let {at}: u64 = 0u64"),
            format!("let {state_n}: u64 = 0u64"),
            format!("let {chunk}: u64 = 0u64"),
            // IncreasingUniform::new(rng, 0) starts with one remaining slot;
            // the first index is therefore zero without an entropy draw.
            format!("let {remaining}: u64 = 1u64"),
            format!("while {at} < {len} {fast_loop}"),
        ]);
        let slow_loop = block(&[
            format!("let {width}: u64 = {at} + 1u64"),
            format!("{place}.swap({at}, baRandUsizeExclusive(0u64, {width}))"),
            format!("{at} += 1u64"),
        ]);
        let slow = block(&[
            format!("let {at}: u64 = 0u64"),
            format!("while {at} < {len} {slow_loop}"),
        ]);
        lines.push(format!("let {len}: u64 = {place}.len()"));
        lines.push(format!(
            "if {len} > 1u64 {{ if {len} < 4294967295u64 {fast} else {slow} }}"
        ));
        lines.push("()".into());
        Ok(Some(block(&lines)))
    }
}
